//! Project identity that still matches across worktrees and drive-letter case.
//!
//! A page stores one or more keys. A match is any shared key: the git remote
//! `owner/repo` when one exists, the normalized folder path, or the folder name.

use std::path::{Path, PathBuf};

use crate::cli_sessions::normalize_cwd_path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectIdentity {
    pub keys: Vec<String>,
}

pub fn identity_for(cwd: &str) -> ProjectIdentity {
    let mut keys = Vec::new();
    let path = normalize_cwd_path(cwd);
    if let Some(repo) = repo_key(cwd) {
        push_key(&mut keys, &repo);
    }
    if !path.is_empty() {
        push_key(&mut keys, &path);
        if let Some(name) = folder_name(&path) {
            push_key(&mut keys, &name);
        }
    }
    ProjectIdentity { keys }
}

pub fn matches(projects: &[String], identity: &ProjectIdentity) -> bool {
    if identity.keys.is_empty() {
        return false;
    }
    projects.iter().any(|project| {
        let key = normalize_cwd_path(project);
        !key.is_empty() && identity.keys.iter().any(|candidate| candidate == &key)
    })
}

pub fn format_block(identity: &ProjectIdentity) -> String {
    let mut out = String::from("project-keys:\n");
    if identity.keys.is_empty() {
        out.push_str("- (none)\n");
        return out;
    }
    for key in &identity.keys {
        out.push_str("- ");
        out.push_str(key);
        out.push('\n');
    }
    out
}

fn push_key(keys: &mut Vec<String>, key: &str) {
    let key = normalize_cwd_path(key);
    if key.is_empty() || keys.iter().any(|item| item == &key) {
        return;
    }
    keys.push(key);
}

fn folder_name(path: &str) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or("").trim();
    if name.is_empty() || name.ends_with(':') {
        return None;
    }
    Some(name.to_string())
}

fn repo_key(cwd: &str) -> Option<String> {
    let start = PathBuf::from(cwd.trim());
    if !start.exists() {
        return None;
    }
    let root = git_root(&start)?;
    let url = git_remote(&root)?;
    parse_owner_repo(&url)
}

fn git_root(start: &Path) -> Option<PathBuf> {
    let mut cursor = if start.is_file() {
        start.parent()?.to_path_buf()
    } else {
        start.to_path_buf()
    };
    for _ in 0..32 {
        if cursor.join(".git").exists() {
            return Some(cursor);
        }
        cursor = cursor.parent()?.to_path_buf();
    }
    None
}

fn git_remote(root: &Path) -> Option<String> {
    let output = crate::process_util::command("git")
        .args(["-C"])
        .arg(root)
        .args(["remote", "get-url", "origin"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn parse_owner_repo(url: &str) -> Option<String> {
    let text = url
        .trim()
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .trim_end_matches(".GIT");
    if text.is_empty() {
        return None;
    }
    if let Some(rest) = text.split_once(':').map(|(_, rest)| rest) {
        if !rest.contains("://") && rest.contains('/') {
            return last_two(rest);
        }
    }
    let path = text.split_once("://").map(|(_, rest)| rest).unwrap_or(text);
    let path = path.split_once('/').map(|(_, rest)| rest).unwrap_or(path);
    last_two(path)
}

fn last_two(path: &str) -> Option<String> {
    let parts: Vec<&str> = path
        .trim_start_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() < 2 {
        return None;
    }
    let owner = parts[parts.len() - 2];
    let repo = parts[parts.len() - 1];
    if owner.contains(' ') || repo.contains(' ') {
        return None;
    }
    Some(normalize_cwd_path(&format!("{owner}/{repo}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_urls_become_owner_repo() {
        assert_eq!(
            parse_owner_repo("git@github.com:Atlas/Grok-App.git").as_deref(),
            Some("atlas/grok-app")
        );
        assert_eq!(
            parse_owner_repo("https://github.com/Atlas/Grok-App").as_deref(),
            Some("atlas/grok-app")
        );
        assert!(parse_owner_repo("not a remote").is_none());
    }

    #[test]
    fn path_and_folder_match_without_a_git_remote() {
        let left = identity_for(r"E:\Notes\Demo");
        let right = identity_for("e:/notes/demo");
        assert!(left.keys.iter().any(|key| key == "e:/notes/demo"));
        assert!(left.keys.iter().any(|key| key == "demo"));
        assert!(matches(&["E:/Notes/Demo".into()], &right));
        assert!(matches(&["demo".into()], &left));
        assert!(!matches(&["other".into()], &left));
    }
}
