use super::*;
use russh_sftp::client::Config;
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    process::{Child, Command},
    time::timeout,
};

pub(super) struct Transport {
    pub client: Arc<SftpSession>,
    ssh: Option<Child>,
    runtime: tokio::runtime::Handle,
}

impl Transport {
    fn shutdown(&mut self) -> Option<tokio::task::JoinHandle<bool>> {
        let mut child = self.ssh.take()?;
        let client = self.client.clone();
        // Dropping the child immediately would abort SSH before its channel
        // close handshake. kill_on_drop still bounds a hung server's lifetime.
        Some(self.runtime.spawn(async move {
            let _ = client.close().await;
            matches!(
                timeout(Duration::from_secs(3), child.wait()).await,
                Ok(Ok(_))
            )
        }))
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        drop(self.shutdown());
    }
}

fn args(profile: &JumpProfile) -> Result<Vec<String>, String> {
    let mut args = profile.argv()?;
    // Keep identity, aliases, jump hosts and per-profile compatibility flags.
    // The interactive terminal must already have verified the server.
    args[0] = "-T".into();
    for arg in &mut args {
        if arg == "StrictHostKeyChecking=ask" {
            *arg = "StrictHostKeyChecking=yes".into();
        }
    }
    args.splice(
        0..0,
        [
            "-s",
            "-o",
            "ConnectTimeout=20",
            "-o",
            "ServerAliveInterval=30",
            "-o",
            "ServerAliveCountMax=3",
        ]
        .map(String::from),
    );
    args.push("sftp".into());
    Ok(args)
}

async fn prompts(link: &Link, listener: TcpListener, secret: String) -> Result<Transport, String> {
    loop {
        let (mut socket, _) = listener.accept().await.map_err(err)?;
        let mut bytes = vec![];
        if !matches!(
            timeout(
                Duration::from_secs(2),
                (&mut socket).take(2049).read_to_end(&mut bytes)
            )
            .await,
            Ok(Ok(_))
        ) || bytes.len() > 2048
            || !bytes.starts_with(secret.as_bytes())
        {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes[secret.len()..])
            .chars()
            .filter(|c| !c.is_control())
            .take(300)
            .collect::<String>();
        let (tx, rx) = tokio::sync::oneshot::channel();
        link.state.lock().auth = Some((uuid(), text, tx));
        let value = timeout(Duration::from_secs(120), rx)
            .await
            .map_err(err)?
            .map_err(err)?;
        socket.write_all(value.as_bytes()).await.map_err(err)?;
        socket.shutdown().await.map_err(err)?;
    }
}

pub(super) async fn connect(profile: &JumpProfile, link: &Link) -> Result<Transport, String> {
    start(args(profile)?, std::env::current_exe().map_err(err)?, link).await
}

async fn start(
    options: Vec<String>,
    helper: std::path::PathBuf,
    link: &Link,
) -> Result<Transport, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(err)?;
    let secret = uuid();
    let mut ssh = Command::new("ssh");
    ssh.args(options)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("SSH_ASKPASS", helper)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env_remove("SSH_ASKPASS_PROMPT")
        .env(
            "ATLAS_SFTP_PROMPT",
            format!("{}:{}", listener.local_addr().map_err(err)?.port(), secret),
        )
        .env(
            "DISPLAY",
            std::env::var_os("DISPLAY").unwrap_or_else(|| ":0".into()),
        )
        .kill_on_drop(true);
    #[cfg(windows)]
    ssh.creation_flags(0x0800_0000);
    let mut child = ssh.spawn().map_err(err)?;
    // ChildStdin::shutdown may only flush. Relay the write half through a
    // bounded pipe so SFTP shutdown delivers a real EOF even as stdout drains.
    let mut input = child.stdin.take().unwrap();
    let (tx, mut rx) = tokio::io::duplex(128 * 1024);
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut rx, &mut input).await;
    });
    let stream = tokio::io::join(child.stdout.take().unwrap(), tx);
    let cfg = Config {
        request_timeout_secs: 180,
        ..Default::default()
    };
    tokio::select! {
        result=SftpSession::new_with_config(stream,cfg)=>{
            let client=result.map_err(err)?;
            client.set_timeout(30);
            Ok(Transport{client:Arc::new(client),ssh:Some(child),runtime:tokio::runtime::Handle::current()})
        },
        result=prompts(link,listener,secret)=>result,
        _=link.closed.notified()=>Err("CANCELLED".into()),
        _=tokio::time::sleep(Duration::from_secs(180))=>Err("TIMEOUT".into()),
    }
}

#[test]
fn subsystem_never_allocates_pty_or_asks_for_host_keys() {
    let p = JumpProfile {
        host: "gateway.test".into(),
        user: "someone".into(),
        port: 2222,
        legacy_host_key: true,
        key_path: None,
        ssh_alias: None,
    };
    let a = args(&p).unwrap();
    assert_eq!(&a[a.len() - 3..], ["--", "gateway.test", "sftp"]);
    for option in [
        "-s",
        "-T",
        "StrictHostKeyChecking=yes",
        "HostKeyAlgorithms=+ssh-rsa",
    ] {
        assert!(a.iter().any(|v| v == option));
    }
    assert!(!a.iter().any(|v| v == "-tt"));
}

#[tokio::test]
#[ignore = "run via scripts/test-sftp-loopback.py with an isolated SSH server"]
async fn loopback_password_round_trip() {
    use std::{env, path::PathBuf};
    let root = PathBuf::from(env::var_os("ATLAS_TEST_ROOT").unwrap());
    let host_file = root.join("hosts");
    let profile = JumpProfile {
        host: "127.0.0.1".into(),
        user: "fixture".into(),
        port: env::var("ATLAS_TEST_PORT").unwrap().parse().unwrap(),
        legacy_host_key: false,
        key_path: None,
        ssh_alias: None,
    };
    let mut options = args(&profile).unwrap();
    options.splice(
        0..0,
        [
            "-o".to_owned(),
            format!(
                "UserKnownHostsFile=\"{}\"",
                host_file.display().to_string().replace('\\', "/")
            ),
        ],
    );
    let link = Link::default();
    let prompt = async {
        for _ in 0..300 {
            if let Some((_, _, tx)) = link.state.lock().auth.take() {
                tx.send("local-fixture".into()).unwrap();
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("missing password request");
    };
    let helper = PathBuf::from(env::var_os("ATLAS_TEST_HELPER").unwrap());
    let (session, _) = tokio::join!(start(options, helper, &link), prompt);
    let mut session = session.unwrap();
    let c = &session.client;
    let local = root.to_str().unwrap();
    let data = (0..220000).map(|n| (n % 256) as u8).collect::<Vec<_>>();
    std::fs::write(root.join("a file.bin"), &data).unwrap();
    let operation = |action: &str, name: &str| Op {
        action: action.into(),
        dir: "/".into(),
        name: name.into(),
        new_name: "second.bin".into(),
    };
    let mkdir = operation("mkdir", "out");
    transfer::run(c, &link, &mkdir, local, false, false)
        .await
        .unwrap();
    let upload = operation("upload", "a file.bin");
    let sent = transfer::run(c, &link, &upload, local, false, true)
        .await
        .unwrap();
    assert_eq!(
        transfer::run(c, &link, &upload, local, false, true)
            .await
            .unwrap_err(),
        "EXISTS"
    );
    transfer::run(c, &link, &upload, local, true, true)
        .await
        .unwrap();
    transfer::run(
        c,
        &link,
        &operation("rename", "a file.bin"),
        local,
        false,
        true,
    )
    .await
    .unwrap();
    let received = transfer::run(
        c,
        &link,
        &operation("download", "second.bin"),
        local,
        false,
        true,
    )
    .await
    .unwrap();
    assert_eq!(sent["sha256"], received["sha256"]);
    assert_eq!(std::fs::read(root.join("second.bin")).unwrap(), data);
    transfer::run(
        c,
        &link,
        &operation("delete", "second.bin"),
        local,
        false,
        true,
    )
    .await
    .unwrap();
    transfer::run(c, &link, &operation("delete", "out"), local, false, true)
        .await
        .unwrap();
    let listing = transfer::run(c, &link, &operation("list", ""), local, false, true)
        .await
        .unwrap();
    assert_eq!(listing["entries"], json!([]));
    std::fs::create_dir_all(root.join("tree/child")).unwrap();
    std::fs::write(root.join("tree/child/test.txt"), b"contents").unwrap();
    let tree = operation("upload", "tree");
    assert!(transfer::run(c, &link, &tree, local, false, true)
        .await
        .is_err());
    let info = transfer::run(c, &link, &tree, local, false, false)
        .await
        .unwrap();
    assert_eq!(info["files"], 1);
    assert_eq!(c.read("/tree/child/test.txt").await.unwrap(), b"contents");
    assert!(
        session.shutdown().unwrap().await.unwrap(),
        "SSH did not exit after SFTP EOF"
    );
}
