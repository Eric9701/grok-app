//! OpenSSH invokes the desktop executable as SSH_ASKPASS. No passwords in argv,
//! environment, files or logs. Never approve host-key/capability confirmations.
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};

pub fn answer() -> io::Result<()> {
    let fail = || io::Error::from(io::ErrorKind::PermissionDenied);
    if std::env::var_os("SSH_ASKPASS_PROMPT").is_some() {
        return Err(fail());
    }
    let config = std::env::var("ATLAS_SFTP_PROMPT").map_err(|_| fail())?;
    let (port, secret) = config.split_once(':').ok_or_else(fail)?;
    let mut socket = TcpStream::connect((
        Ipv4Addr::LOCALHOST,
        port.parse::<u16>().map_err(|_| fail())?,
    ))?;
    socket.set_read_timeout(Some(Duration::from_secs(125)))?;
    let prompt = std::env::args_os().nth(1).ok_or_else(fail)?;
    socket.write_all(secret.as_bytes())?;
    socket.write_all(prompt.to_string_lossy().as_bytes())?;
    socket.shutdown(std::net::Shutdown::Write)?;
    let mut value = Vec::new();
    socket.take(4097).read_to_end(&mut value)?;
    if value.is_empty() || value.len() > 4096 {
        return Err(fail());
    }
    let mut out = io::stdout().lock();
    out.write_all(&value)?;
    out.flush()
}
