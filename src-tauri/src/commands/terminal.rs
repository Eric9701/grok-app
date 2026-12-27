// Side Workbench: interactive PTY + path probe + embedded browser automation.

use std::path::Path;
use tauri::AppHandle;

use crate::pty_host;
use crate::side_browser_host::{self, SideBrowserInfo};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathExistsManyResult {
    pub existing: Vec<String>,
}

/// Soft path existence probe (optional diagnostics).
#[tauri::command]
pub async fn path_exists_many(paths: Vec<String>) -> Result<PathExistsManyResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let existing: Vec<String> = paths
            .into_iter()
            .filter(|p| {
                let t = p.trim();
                !t.is_empty() && Path::new(t).exists()
            })
            .collect();
        PathExistsManyResult { existing }
    })
    .await
    .map_err(|e| format!("path_exists_many join: {e}"))
}

/// Spawn interactive login shell PTY (`$SHELL -l -i`). Streams on `terminal://data`.
/// When `ssh_alias` is set, the PTY runs `ssh -tt` on that host instead.
#[tauri::command]
pub async fn terminal_pty_spawn(
    app: AppHandle,
    session_id: Option<String>,
    project_path: Option<String>,
    ssh_alias: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
) -> Result<pty_host::PtySpawnResult, String> {
    let cols = cols.unwrap_or(80);
    let rows = rows.unwrap_or(24);
    tauri::async_runtime::spawn_blocking(move || {
        pty_host::spawn(app, session_id, project_path, ssh_alias, cols, rows, None)
    })
    .await
    .map_err(|e| format!("terminal_pty_spawn join: {e}"))?
}

#[tauri::command]
pub async fn remote_terminal_pick_key(webview: tauri::Webview) -> Result<Option<String>, String> {
    browser_caller(&webview)?;
    tauri::async_runtime::spawn_blocking(|| {
        rfd::FileDialog::new().set_directory(crate::process_util::user_home().join(".ssh"))
            .pick_file().map(|path|path.to_string_lossy().into_owned())
    }).await.map_err(|_| "INVALID_IDENTITY_FILE".into())
}

#[tauri::command]
pub async fn remote_terminal_request(
    app: AppHandle, webview: tauri::Webview, chat: String, id: String, consume: bool,
) -> Result<String, String> {
    browser_caller(&webview)?;
    session_context(&chat)?;
    crate::terminal_automation::connection_name(&app, &chat, &id, consume)
}

#[tauri::command]
pub async fn jump_terminal_spawn(
    app: AppHandle,
    webview: tauri::Webview,
    chat: String,
    profile: crate::terminal_automation::JumpProfile,
    stream: tauri::ipc::Channel<serde_json::Value>,
    cols: u16,
    rows: u16,
) -> Result<pty_host::PtySpawnResult, String> {
    let owner = browser_caller(&webview)?.to_owned();
    if let Some(alias) = profile.ssh_alias.as_deref() {
        let known_project = store::load_projects().iter()
            .any(|p| p.trusted && p.ssh_alias.as_deref() == Some(alias));
        if !known_project && !crate::ssh_remote::ssh_list_hosts().await?.hosts.iter().any(|h| h.alias == alias) {
            return Err("UNKNOWN_SSH_ALIAS".into());
        }
    }
    tauri::async_runtime::spawn_blocking(move || {
        // Manual SSH is independent of the Atlas runtime. Trust and runtime
        // eligibility are enforced separately when sharing or resuming.
        let exists = || store::load_sessions_index().iter().any(|s| s.id == chat);
        if !exists() {
            return Err("NOT_BOUND".into());
        }
        let spawned = pty_host::spawn(
            app, None, None, None, cols, rows, Some((profile, owner, chat.clone(), stream)),
        )?;
        if !exists() {
            let _ = pty_host::kill(&spawned.session_id);
            return Err("NOT_BOUND".into());
        }
        Ok(spawned)
    })
    .await
    .map_err(|_| "SSH_UNAVAILABLE".to_string())?
}

#[tauri::command]
pub async fn jump_terminal_control(
    app: AppHandle,
    webview: tauri::Webview,
    request: crate::terminal_automation::Control,
) -> Result<serde_json::Value, String> {
    let owner = browser_caller(&webview)?.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        if request.needs_session_check() {
            session_context(&request.chat)?;
        }
        crate::terminal_automation::control(&app, &owner, request)
    })
    .await
    .map_err(|_| "NOT_BOUND".to_string())?
}

#[tauri::command]
pub async fn terminal_files(
    app: AppHandle,
    webview: tauri::Webview,
    request: crate::terminal_automation::sftp::UiRequest,
) -> Result<serde_json::Value, String> {
    let owner = browser_caller(&webview)?.to_owned();
    crate::terminal_automation::sftp::control(&app, &owner, request).await
}

/// Write UTF-8 input to a PTY session (keystrokes from xterm).
#[tauri::command]
pub async fn terminal_pty_write(
    webview: tauri::Webview,
    session_id: String,
    data: String,
) -> Result<(), String> {
    crate::terminal_automation::check_owner(&session_id, webview.label())?;
    tauri::async_runtime::spawn_blocking(move || pty_host::write_bytes(&session_id, &data))
        .await
        .map_err(|e| format!("terminal_pty_write join: {e}"))?
}

/// Resize PTY when the terminal view changes.
#[tauri::command]
pub async fn terminal_pty_resize(
    webview: tauri::Webview,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    crate::terminal_automation::check_owner(&session_id, webview.label())?;
    tauri::async_runtime::spawn_blocking(move || pty_host::resize(&session_id, cols, rows))
        .await
        .map_err(|e| format!("terminal_pty_resize join: {e}"))?
}

/// Tear down a PTY session.
#[tauri::command]
pub async fn terminal_pty_kill(
    webview: tauri::Webview,
    session_id: String,
) -> Result<(), String> {
    crate::terminal_automation::check_owner(&session_id, webview.label())?;
    tauri::async_runtime::spawn_blocking(move || pty_host::kill(&session_id))
        .await
        .map_err(|e| format!("terminal_pty_kill join: {e}"))?
}

// ── Embedded side browser automation (in-app Webview only) ──────────────

/// Create/replace a side-browser child webview with download save-dialog wiring.
/// Prefer this over frontend `new Webview()` so WKWebView downloads can prompt.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn side_browser_create(
    app: AppHandle,
    label: String,
    url: String,
    window_label: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), String> {
    // `Window::add_child` dispatches work to the platform event loop and waits
    // for completion. Running it inside a synchronous IPC command can occupy
    // that same loop on Windows, leaving WebView2 half-created (renderer starts,
    // but the command never returns). Match Tauri's own async create_webview
    // command and keep the blocking wait off the UI/invoke thread.
    tauri::async_runtime::spawn_blocking(move || {
        side_browser_host::create(&app, label, url, window_label, x, y, width, height)
    })
    .await
    .map_err(|e| format!("side_browser_create join: {e}"))?
}

#[tauri::command]
pub fn side_browser_close(app: AppHandle, label: String) -> Result<(), String> {
    side_browser_host::close(&app, label)
}

/// Position and size in one call so Windows does not paint the child at (0, 0).
#[tauri::command]
pub fn side_browser_set_bounds(
    app: AppHandle,
    label: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), String> {
    side_browser_host::set_bounds(&app, label, x, y, width, height)
}

#[tauri::command]
pub fn side_browser_list(app: AppHandle) -> Result<Vec<SideBrowserInfo>, String> {
    side_browser_host::list(&app)
}

#[tauri::command]
pub fn side_browser_navigate(app: AppHandle, label: String, url: String) -> Result<(), String> {
    side_browser_host::navigate(&app, label, url)
}

#[tauri::command]
pub fn side_browser_reload(app: AppHandle, label: String) -> Result<(), String> {
    side_browser_host::reload(&app, label)
}

#[tauri::command]
pub fn side_browser_url(app: AppHandle, label: String) -> Result<String, String> {
    side_browser_host::current_url(&app, label)
}

/// Eval waits on the webview callback (up to 15s). Keep that wait off the
/// UI/invoke thread — a sync command here freezes the whole app when the
/// child document is mid-navigation (WK/WebView2 will not answer).
#[tauri::command]
pub async fn side_browser_eval(
    app: AppHandle,
    label: String,
    script: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || side_browser_host::eval(&app, label, script))
        .await
        .map_err(|e| format!("side_browser_eval join: {e}"))?
}

#[tauri::command]
pub async fn side_browser_snapshot(app: AppHandle, label: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || side_browser_host::snapshot(&app, label))
        .await
        .map_err(|e| format!("side_browser_snapshot join: {e}"))?
}

/// Force-inject blob download polyfill into a side-browser webview (idempotent).
#[tauri::command]
pub fn side_browser_install_download_hook(app: AppHandle, label: String) -> Result<(), String> {
    crate::side_browser_blob::install_hook(&app, label)
}
