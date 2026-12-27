"""Run the ignored Rust transport test against an isolated loopback SFTP fixture.
Usage: python scripts/test-sftp-loopback.py <compiled Rust lib test executable>
Requires Paramiko, rustc and OpenSSH. No real hosts, keys or user files.
"""
from pathlib import Path
from tempfile import TemporaryDirectory
import os
import posixpath
import socket
import subprocess
import sys
import threading

import paramiko as ssh


class Login(ssh.ServerInterface):
    def check_auth_password(self, username, password):
        if username == "fixture" and password == "local-fixture":
            return ssh.AUTH_SUCCESSFUL
        return ssh.AUTH_FAILED

    def get_allowed_auths(self, username):
        return "password"

    def check_channel_request(self, kind, chanid):
        if kind == "session":
            return ssh.OPEN_SUCCEEDED
        return ssh.OPEN_FAILED_ADMINISTRATIVELY_PROHIBITED


def guarded(fn):
    def wrap(*args):
        try:
            return fn(*args)
        except OSError as error:
            return ssh.SFTPServer.convert_errno(error.errno)
    return wrap


class Files(ssh.SFTPServerInterface):
    def __init__(self, server, root):
        super().__init__(server)
        self.root = root.resolve()

    def canonicalize(self, path):
        # A Linux-like virtual SFTP tree even on a Windows test host.
        return posixpath.normpath("/" + path.lstrip("/"))

    def path(self, path):
        result = (self.root / path.lstrip("/")).resolve()
        if not result.is_relative_to(self.root):
            raise PermissionError(13, "outside fixture")
        return result

    @guarded
    def stat(self, path):
        return ssh.SFTPAttributes.from_stat(self.path(path).stat())

    lstat = stat

    @guarded
    def list_folder(self, path):
        return [ssh.SFTPAttributes.from_stat(f.stat(), f.name) for f in self.path(path).iterdir()]

    @guarded
    def mkdir(self, path, attr):
        self.path(path).mkdir()
        return ssh.SFTP_OK

    @guarded
    def rmdir(self, path):
        self.path(path).rmdir()
        return ssh.SFTP_OK

    @guarded
    def remove(self, path):
        self.path(path).unlink()
        return ssh.SFTP_OK

    @guarded
    def rename(self, src, dst):
        self.path(src).rename(self.path(dst))
        return ssh.SFTP_OK

    @guarded
    def open(self, path, flags, attr):
        handle = ssh.SFTPHandle(flags)
        if flags & os.O_WRONLY:
            handle.writefile = self.path(path).open("xb")
        else:
            handle.readfile = self.path(path).open("rb")
        return handle


def run(binary):
    with TemporaryDirectory(prefix="atlas sftp ") as temp, socket.socket() as server:
        root = Path(temp)
        (root / "remote").mkdir()
        helper = root / ("askpass.exe" if os.name == "nt" else "askpass")
        code = Path(__file__).resolve().parents[1] / "src-tauri/src/sftp_prompt.rs"
        source = root / "helper.rs"
        source.write_text('#![cfg_attr(windows, windows_subsystem = "windows")]\n'
                          f'#[path=r"{code}"] mod prompt;\n'
                          'fn main(){prompt::answer().unwrap();}\n', encoding="utf-8")
        subprocess.run(["rustc", "--edition=2021", source, "-o", helper], check=True)
        server.bind(("127.0.0.1", 0))
        server.listen(1)
        port = server.getsockname()[1]
        key = ssh.RSAKey.generate(2048)
        (root / "hosts").write_text(f"[127.0.0.1]:{port} {key.get_name()} {key.get_base64()}\n", encoding="ascii")

        def serve():
            conn, _ = server.accept()
            with ssh.Transport(conn) as t:
                t.add_server_key(key)
                t.set_subsystem_handler("sftp", ssh.SFTPServer, Files, root / "remote")
                t.start_server(server=Login())
                t.join(timeout=60)

        thread = threading.Thread(target=serve, daemon=True)
        thread.start()
        env = dict(os.environ, ATLAS_TEST_ROOT=temp, ATLAS_TEST_HELPER=str(helper), ATLAS_TEST_PORT=str(port))
        result = subprocess.run([binary, "loopback_password_round_trip", "--ignored", "--nocapture"],
                                env=env, timeout=75, capture_output=True, text=True)
        print(result.stdout, result.stderr)
        if result.returncode or "1 passed" not in result.stdout:
            raise SystemExit(1)
        thread.join(timeout=5)


if __name__ == "__main__":
    run(sys.argv[1])
