//! ACP entry for the atlas-browser stdio tools.
//! The process receives a connection token, not the session API token.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{automation, platform_supported};

pub const SCRIPT: &str = include_str!("../../../scripts/atlas-browser-mcp.mjs");
const SCRIPT_FILE: &str = "atlas-browser-mcp.mjs";
pub const SERVER_NAME: &str = "atlas-browser";

pub fn node_executable() -> Option<PathBuf> {
    if let Some(found) = crate::official_aux::which_node() {
        let path = PathBuf::from(&found);
        if path.is_absolute() && path.is_file() {
            return Some(path);
        }
    }
    #[cfg(windows)]
    {
        if let Some(path) = where_node() {
            return Some(path);
        }
        for candidate in windows_node_candidates() {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            "/opt/homebrew/bin/node",
            "/usr/local/bin/node",
            "/usr/bin/node",
        ] {
            let path = PathBuf::from(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

pub fn mcp_server_acp_entry(session_id: &str, project_cwd: Option<&str>) -> Option<Value> {
    let session_id = session_id.trim();
    if session_id.is_empty() || !platform_supported() {
        return None;
    }
    if !crate::store::load_settings().browser_automation_enabled {
        return None;
    }
    let cwd = project_cwd.map(str::trim).filter(|s| !s.is_empty())?;
    let project_id = trusted_session_project(session_id, cwd)?;
    let node = node_executable()?;
    let url = crate::session_api::read_endpoint_file()?.url;
    let script = write_script(&mcp_home()).ok()?;
    let token = automation().issue_connection(session_id, &project_id);
    Some(json!({
        "name": SERVER_NAME,
        "command": node.display().to_string(),
        "args": [script.display().to_string()],
        "env": [
            { "name": "GROK_APP_BROWSER_URL", "value": url },
            { "name": "GROK_APP_BROWSER_TOKEN", "value": token }
        ]
    }))
}

pub(crate) fn trusted_session_project(session_id: &str, cwd: &str) -> Option<String> {
    let sessions = crate::store::load_sessions_index();
    let meta = sessions
        .iter()
        .find(|item| item.id == session_id && !item.scheduled)?;
    match crate::agent_runtimes::session_runtime(session_id) {
        crate::agent_runtimes::RuntimeChoice::Legacy => {}
        crate::agent_runtimes::RuntimeChoice::Ready(profile) if profile.kind == "atlas" => {}
        _ => return None,
    }
    let want = Path::new(cwd).canonicalize().ok()?;
    let Some(id) = meta.project_id.as_ref() else {
        // Unbound chats may only use the app-managed default workspace. A CLI
        // import or an explicit cwd elsewhere must not acquire this identity.
        return default_workspace_key(&want, &crate::paths::general_workspace_dir());
    };
    crate::store::load_projects()
        .into_iter()
        .find(|project| {
            &project.id == id
                && project.trusted
                && !project.is_ssh_remote()
                && Path::new(&project.path).canonicalize().ok().as_ref() == Some(&want)
        })
        .map(|project| project.id)
}

fn default_workspace_key(canonical_cwd: &Path, workspace: &Path) -> Option<String> {
    let expected = workspace.canonicalize().ok()?;
    (expected.is_dir() && canonical_cwd == expected)
        .then(|| crate::store::GENERAL_PROJECT_ID.to_owned())
}

fn mcp_home() -> PathBuf {
    crate::paths::app_data_root()
        .join("mcp")
        .join("atlas-browser")
}

fn write_script(home: &Path) -> Result<PathBuf, String> {
    install_at(home, SCRIPT_FILE, SCRIPT)
}

pub(crate) fn install_script(name: &str, file: &str, script: &str) -> Result<PathBuf, String> {
    install_at(&crate::paths::app_data_root().join("mcp").join(name), file, script)
}

fn install_at(home: &Path, file: &str, script: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(home).map_err(|err| err.to_string())?;
    let dest = home.join(file);
    if fs::read_to_string(&dest).ok().as_deref() == Some(script) {
        return Ok(dest);
    }
    let tmp = home.join(format!("{file}.{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&tmp, script).map_err(|err| err.to_string())?;
    if dest.exists() {
        let _ = fs::remove_file(&dest);
    }
    fs::rename(&tmp, &dest).map_err(|err| err.to_string())?;
    Ok(dest)
}

#[cfg(windows)]
fn where_node() -> Option<PathBuf> {
    let output = crate::process_util::command("where")
        .arg("node")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()?
        .lines()
        .find_map(|line| {
            let path = PathBuf::from(line.trim());
            if path.is_absolute() && path.is_file() {
                Some(path)
            } else {
                None
            }
        })
}

#[cfg(windows)]
fn windows_node_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(program_files) = std::env::var("ProgramFiles") {
        out.push(PathBuf::from(program_files).join("nodejs").join("node.exe"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        out.push(
            PathBuf::from(local)
                .join("Programs")
                .join("nodejs")
                .join("node.exe"),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbound_session_requires_the_exact_managed_directory() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = workspace.canonicalize().unwrap();
        assert_eq!(
            default_workspace_key(&root, workspace).as_deref(),
            Some(crate::store::GENERAL_PROJECT_ID)
        );
        assert!(default_workspace_key(&root.join("src"), workspace).is_none());
        assert!(default_workspace_key(root.parent().unwrap(), workspace).is_none());
        assert!(default_workspace_key(&root, &workspace.join("missing-workspace")).is_none());
    }

    #[test]
    fn embedded_script_declares_the_tools_and_not_the_session_token() {
        for tool in [
            "browser_windows",
            "browser_window_status",
            "browser_wait_window",
            "browser_switch_window",
            "browser_close_window",
            "browser_status",
            "browser_snapshot",
            "browser_wait",
            "browser_navigate",
            "browser_fill",
            "browser_click",
            "browser_press",
            "browser_select",
            "browser_scroll",
        ] {
            assert!(SCRIPT.contains(tool), "missing {tool}");
        }
        assert!(SCRIPT.contains("additionalProperties: false"));
        assert!(SCRIPT.contains("GROK_APP_BROWSER_TOKEN"));
        assert!(!SCRIPT.contains("x-grok-token"));
        assert!(!SCRIPT.contains("GROK_APP_PR_MONITOR_ENDPOINT"));
    }
}
