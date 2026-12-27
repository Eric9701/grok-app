use super::*;
use russh_sftp::{
    client::error::Error,
    protocol::{FileAttributes, OpenFlags, StatusCode},
};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
};

// Remote names are untrusted and may become local path components on Windows.
pub(super) fn leaf(s: &str) -> bool {
    let device = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    !s.is_empty()
        && s.len() <= 255
        && !s.ends_with([' ', '.'])
        && !s.chars().any(|c| {
            c.is_control()
                || "/\\:*?\"<>|".contains(c)
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        && !matches!(
            device.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !(device.len() >= 4
            && (device.starts_with("COM") || device.starts_with("LPT"))
            && device[3..].chars().all(|c| c.is_numeric()))
}
fn join(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}
pub(super) async fn directory(c: &SftpSession, dir: &str) -> Result<String, String> {
    if !dir.starts_with('/') || dir.chars().any(char::is_control) {
        return Err("INVALID_PATH".into());
    }
    let path = c.canonicalize(dir).await.map_err(err)?;
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return Err("INVALID_PATH".into());
    }
    Ok(path)
}
fn local_path(dir: &str) -> Result<PathBuf, String> {
    let path = if dir.is_empty() {
        crate::process_util::user_home()
    } else {
        PathBuf::from(dir)
    };
    if !path.is_absolute() || dir.starts_with("\\\\") || dir.starts_with("//") {
        return Err("INVALID_PATH".into());
    }
    Ok(path)
}
pub(super) async fn local(dir: &str) -> ResultV {
    let root = local_path(dir)?;
    let mut entries = Vec::new();
    let mut list = fs::read_dir(&root).await.map_err(err)?;
    while let Some(e) = list.next_entry().await.map_err(err)? {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let Ok(ty) = e.file_type().await else {
            continue;
        };
        if leaf(&name) && (ty.is_dir() || ty.is_file()) {
            entries.push(json!({"name":name,"dir":ty.is_dir(),"path":e.path(),"size":e.metadata().await.map(|v|v.len()).unwrap_or(0)}));
        }
    }
    Ok(json!({"dir":root,"parent":root.parent(),"entries":entries}))
}
fn check(l: &Link) -> Result<(), String> {
    if l.cancel.load(Ordering::Acquire) {
        return Err("CANCELLED".into());
    }
    let p = l.state.lock();
    if p.running.is_some()
        && p.heartbeat
            .is_none_or(|t| t.elapsed() > Duration::from_secs(8))
    {
        return Err("EXPIRED".into());
    }
    Ok(())
}
async fn copy<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    mut from: R,
    mut to: W,
    size: u64,
    l: &Link,
    verify: bool,
) -> Result<String, String> {
    let mut buf = vec![0; 64 * 1024];
    let mut digest = Sha256::new();
    let mut count = 0u64;
    loop {
        check(l)?;
        let n = from.read(&mut buf).await.map_err(err)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > size {
            return Err("CHANGED".into());
        }
        to.write_all(&buf[..n]).await.map_err(err)?;
        digest.update(&buf[..n]);
        if let Some(progress) = l.state.lock().progress.as_mut() {
            progress["bytes"] = json!(count);
            progress["total"] = json!(size);
            progress["verify"] = json!(verify);
        }
    }
    if count != size {
        return Err("CHANGED".into());
    }
    to.flush().await.map_err(err)?;
    check(l)?;
    Ok(format!("{:x}", digest.finalize()))
}

async fn metadata(c: &SftpSession, path: &str) -> Result<Option<FileAttributes>, String> {
    match c.symlink_metadata(path).await {
        Ok(m) => Ok(Some(m)),
        Err(Error::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(None),
        Err(e) => Err(err(e)),
    }
}

// Stage into an exclusive sibling file. Never truncate a destination on failure.
async fn upload(
    c: &SftpSession,
    l: &Link,
    src: &Path,
    dir: &str,
    name: &str,
    overwrite: bool,
) -> ResultV {
    let dest = join(dir, name);
    let old = metadata(c, &dest).await?;
    if let Some(m) = &old {
        if !m.file_type().is_file() || !overwrite {
            return Err("EXISTS".into());
        }
    }
    let file = fs::File::open(src).await.map_err(err)?;
    let size = file.metadata().await.map_err(err)?.len();
    let tmp = join(dir, &format!(".atlas-{}.part", uuid()));
    let mut attrs = FileAttributes::empty();
    // Keep the ordinary permission bits when replacing a deployable file,
    // never propagate setuid/setgid bits to newly uploaded content.
    attrs.permissions = Some(old.as_ref().and_then(|m| m.permissions).unwrap_or(0o600) & 0o777);
    let mut out = c
        .open_with_flags_and_attributes(
            &tmp,
            OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
            attrs,
        )
        .await
        .map_err(err)?;
    let result = async {
        let hash = copy(file, &mut out, size, l, false).await?;
        out.close().await.map_err(err)?;
        let actual = copy(
            c.open(&tmp).await.map_err(err)?,
            tokio::io::sink(),
            size,
            l,
            true,
        )
        .await?;
        if hash != actual {
            return Err("CHANGED".into());
        }
        check(l)?;
        if let Some(prev) = old {
            let now = metadata(c, &dest).await?.ok_or("CHANGED")?;
            if !now.file_type().is_file() || prev.size != now.size || prev.mtime != now.mtime {
                return Err("CHANGED".into());
            }
            let backup = join(dir, &format!(".atlas-{}.bak", uuid()));
            c.rename(&dest, &backup).await.map_err(err)?;
            if c.rename(&tmp, &dest).await.is_err() {
                c.rename(&backup, &dest)
                    .await
                    .map_err(|_| format!("RESTORE: {backup}"))?;
                return Err("SFTP_IO".into());
            }
            c.remove_file(&backup)
                .await
                .map_err(|_| format!("BACKUP: {backup}"))?;
        } else {
            if metadata(c, &dest).await?.is_some() {
                return Err("EXISTS".into());
            }
            c.rename(&tmp, &dest).await.map_err(err)?;
        }
        Ok(json!({"sha256":hash,"size":size}))
    }
    .await;
    if result.is_err() {
        let _ = c.remove_file(&tmp).await;
    }
    result
}

async fn download(
    c: &SftpSession,
    l: &Link,
    src: &str,
    root: &Path,
    name: &str,
    size: u64,
    overwrite: bool,
) -> ResultV {
    let target = root.join(name);
    if let Ok(m) = fs::symlink_metadata(&target).await {
        if !m.is_file() || !overwrite {
            return Err("EXISTS".into());
        }
    }
    let tmp = root.join(format!(".atlas-{}.part", uuid()));
    let file = c.open(src).await.map_err(err)?;
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    let out = options.open(&tmp).await.map_err(err)?;
    let result = async {
        let hash = copy(file, out, size, l, false).await?;
        let actual = copy(
            fs::File::open(&tmp).await.map_err(err)?,
            tokio::io::sink(),
            size,
            l,
            true,
        )
        .await?;
        if hash != actual {
            return Err("CHANGED".into());
        }
        if overwrite {
            fs::rename(&tmp, &target).await.map_err(err)?;
        } else {
            fs::hard_link(&tmp, &target).await.map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    "EXISTS".to_string()
                } else {
                    err(e)
                }
            })?;
            fs::remove_file(&tmp).await.map_err(err)?;
        }
        Ok(json!({"sha256":hash,"size":size}))
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_file(tmp).await;
    }
    result
}

async fn folder(c: &SftpSession, l: &Link, src: PathBuf, target: String) -> ResultV {
    // Require a fresh directory. No merges or following local symlinks.
    let mut todo = vec![(src, target)];
    let mut files = 0;
    while let Some((src, dest)) = todo.pop() {
        check(l)?;
        if metadata(c, &dest).await?.is_some() {
            return Err("EXISTS".into());
        }
        c.create_dir(&dest).await.map_err(err)?;
        let mut list = fs::read_dir(src).await.map_err(err)?;
        while let Some(e) = list.next_entry().await.map_err(err)? {
            check(l)?;
            let name = e.file_name().into_string().map_err(err)?;
            let ty = e.file_type().await.map_err(err)?;
            if !leaf(&name) || !(ty.is_dir() || ty.is_file()) {
                return Err("INVALID_PATH".into());
            }
            if ty.is_dir() {
                todo.push((e.path(), join(&dest, &name)));
            } else {
                upload(c, l, &e.path(), &dest, &name, false).await?;
                files += 1;
            }
        }
    }
    Ok(json!({"files":files}))
}
pub(super) async fn run(
    c: &SftpSession,
    l: &Link,
    op: &Op,
    local: &str,
    overwrite: bool,
    ai: bool,
) -> ResultV {
    let dir = directory(c, &op.dir).await?;
    if (ai || op.action != "list") && dir != op.dir {
        return Err("CHANGED".into());
    }
    check(l)?;
    if op.action == "list" {
        let mut items = vec![];
        let cap = if ai { 200 } else { 10000 };
        for entry in c.read_dir(&dir).await.map_err(err)? {
            let name = entry.file_name();
            let ty = entry.file_type();
            if !leaf(&name) || !(ty.is_dir() || ty.is_file()) {
                continue;
            }
            if items.len() == cap {
                return Ok(json!({"entries":items,"dir":dir,"truncated":true}));
            }
            items.push(json!({"name":name,"size":entry.metadata().len(),"dir":ty.is_dir()}));
        }
        return Ok(json!({"dir":dir,"entries":items}));
    }
    if !leaf(&op.name) {
        return Err("INVALID_PATH".into());
    }
    let path = join(&dir, &op.name);
    if op.action == "mkdir" {
        c.create_dir(path).await.map_err(err)?;
        return Ok(json!({}));
    }
    if op.action == "upload" {
        let src = local_path(local)?.join(&op.name);
        let ty = fs::symlink_metadata(&src).await.map_err(err)?;
        if ty.is_dir() && !ai {
            if metadata(c, &path).await?.is_some() {
                return Err("EXISTS".into());
            }
            let stage = join(&dir, &format!(".atlas-{}.part", uuid()));
            // Never merge into an existing tree. If interrupted, retain the
            // staging path so the operator can inspect partial files safely.
            let result = folder(c, l, src, stage.clone())
                .await
                .map_err(|error| format!("{error}: {stage}"))?;
            check(l).map_err(|error| format!("{error}: {stage}"))?;
            if metadata(c, &path).await?.is_some() {
                return Err(format!("EXISTS: {stage}"));
            }
            c.rename(&stage, path)
                .await
                .map_err(|_| format!("SFTP_IO: {stage}"))?;
            return Ok(result);
        }
        if !ty.is_file() {
            return Err("INVALID_PATH".into());
        }
        return upload(c, l, &src, &dir, &op.name, overwrite).await;
    }
    let m = metadata(c, &path).await?.ok_or("MISSING")?;
    let ty = m.file_type();
    if !ty.is_dir() && !ty.is_file() {
        return Err("INVALID_PATH".into());
    }
    check(l)?;
    match op.action.as_str() {
        "stat" => {
            return Ok(json!({"name":op.name,"dir":ty.is_dir(),"size":m.len(),"modified":m.mtime}))
        }
        "download" if ty.is_file() => {
            return download(
                c,
                l,
                &path,
                &local_path(local)?,
                &op.name,
                m.size.ok_or("MISSING")?,
                overwrite,
            )
            .await
        }
        "rename" if leaf(&op.new_name) => {
            let dest = join(&dir, &op.new_name);
            if metadata(c, &dest).await?.is_some() {
                return Err("EXISTS".into());
            }
            c.rename(path, dest).await.map_err(err)?;
        }
        "delete" if ty.is_dir() => c.remove_dir(path).await.map_err(err)?,
        "delete" => c.remove_file(path).await.map_err(err)?,
        _ => return Err("INVALID_ACTION".into()),
    }
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_escaping_or_ambiguous_names() {
        for s in [
            "",
            "..",
            ".",
            "../x",
            "a/b",
            "a\\b",
            "X:stream",
            "NUL.txt",
            "com1",
            "a\nb",
            "a\u{202e}x",
            "foo.",
        ] {
            assert!(!leaf(s), "{s}")
        }
        assert!(leaf("工单 1.zip"));
    }
    #[tokio::test]
    async fn binary_hash_bounds_and_cancellation() {
        let l = Link::default();
        let mut dst = vec![];
        let data = &b"abc"[..];
        assert_eq!(
            copy(data, &mut dst, 3, &l, false).await.unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(dst, data);
        assert!(copy(data, tokio::io::sink(), 2, &l, false).await.is_err());
        l.cancel.store(true, Ordering::Release);
        assert_eq!(
            copy(data, tokio::io::sink(), 3, &l, false)
                .await
                .unwrap_err(),
            "CANCELLED"
        );
    }
}
