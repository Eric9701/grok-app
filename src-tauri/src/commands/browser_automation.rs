// Trusted-window controls for browser automation.
// The calling window is taken from Tauri, never from an argument.

use crate::browser_automation::driver::WebViewDriver;
use crate::browser_automation::{automation, platform_supported, readiness};

// The side browser is an add_child Webview. Once it exists Tauri cannot
// extract WebviewWindow even for the app UI. Check the actual IPC sender
// as well as its parent so that the child cannot act on behalf of the UI.
fn browser_ui_label<'a>(sender: &'a str, parent: &str) -> Result<&'a str, String> {
    if sender == parent
        && (sender == MAIN_WINDOW_LABEL || sender.starts_with(SESSION_WINDOW_LABEL_PREFIX))
    {
        Ok(sender)
    } else {
        Err("ACTION_DENIED".into())
    }
}

fn browser_caller(webview: &tauri::Webview) -> Result<&str, String> {
    browser_ui_label(webview.label(), webview.window_ref().label())
}

fn code(err: crate::browser_automation::types::Fail) -> String {
    err.code.to_string()
}

fn session_context(session_id: &str) -> Result<(String, Option<String>, String), String> {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return Err("NOT_BOUND".into());
    }
    let sessions = store::load_sessions_index();
    let meta = sessions
        .iter()
        .find(|item| item.id == session_id)
        .ok_or_else(|| "NOT_BOUND".to_string())?;
    if meta.scheduled {
        return Err("ACTION_DENIED".into());
    }
    if let Some(id) = &meta.project_id {
        let projects = store::load_projects();
        if !projects
            .iter()
            .any(|p| &p.id == id && p.trusted && !p.is_ssh_remote())
        {
            return Err("ACTION_DENIED".into());
        }
    }
    if !crate::browser_automation::runtime_allows_browser(
        crate::agent_runtimes::session_profile_id(session_id).as_deref(),
    ) {
        return Err("ACTION_DENIED".into());
    }
    let title = {
        let trimmed = meta.title.trim();
        if trimmed.is_empty() {
            session_id.to_string()
        } else {
            trimmed.to_string()
        }
    };
    Ok((session_id.to_string(), meta.project_id.clone(), title))
}

#[tauri::command]
pub fn browser_automation_readiness(
    webview: tauri::Webview,
) -> Result<crate::browser_automation::types::Readiness, String> {
    browser_caller(&webview)?;
    Ok(readiness())
}

#[tauri::command]
pub fn browser_automation_attach(
    webview: tauri::Webview,
    tab_id: String,
    client_seq: u64,
) -> Result<crate::browser_automation::types::AttachResult, String> {
    if tab_id.starts_with("native_") {
        return Err("ACTION_DENIED".into());
    }
    automation()
        .attach(browser_caller(&webview)?, &tab_id, client_seq)
        .map_err(code)
}

#[tauri::command]
pub fn browser_automation_detach(
    webview: tauri::Webview,
    view_id: String,
    generation: u64,
) -> Result<(), String> {
    automation()
        .detach(browser_caller(&webview)?, &view_id, generation)
        .map_err(code)
}

#[tauri::command]
pub fn browser_automation_visibility(
    webview: tauri::Webview,
    view_id: String,
    generation: u64,
    visible: bool,
) -> Result<crate::browser_automation::types::AutomationState, String> {
    automation()
        .set_visible(browser_caller(&webview)?, &view_id, generation, visible)
        .map_err(code)
}

#[tauri::command]
pub fn browser_automation_state(
    app: AppHandle,
    webview: tauri::Webview,
    tab_id: String,
) -> Result<crate::browser_automation::types::AutomationState, String> {
    Ok(automation().page_state(browser_caller(&webview)?, &tab_id, &WebViewDriver::new(app)))
}

#[tauri::command]
pub fn browser_automation_grant(
    app: AppHandle,
    mgr: State<'_, Arc<SessionManager>>,
    webview: tauri::Webview,
    tab_id: String,
    session_id: String,
    mode: String,
    expected_origin: String,
) -> Result<crate::browser_automation::types::GrantResult, String> {
    let caller = browser_caller(&webview)?;
    if !store::load_settings().browser_automation_enabled || !platform_supported() {
        return Err("BRIDGE_UNAVAILABLE".into());
    }
    let (session_id, project_id, title) = session_context(&session_id)?;
    if mgr.current_context_ids() != (project_id.clone(), Some(session_id.clone())) {
        return Err("NOT_BOUND".into());
    }
    let driver = WebViewDriver::new(app);
    automation()
        .bind_grant(
            caller,
            &tab_id,
            &session_id,
            // bind_grant also requires the matching live MCP connection, issued
            // for an unbound chat only after checking its actual workspace.
            project_id.as_deref().unwrap_or(store::GENERAL_PROJECT_ID),
            &title,
            &mode,
            &expected_origin,
            crate::browser_automation::current_policy,
            &driver,
        )
        .map_err(code)
}

#[tauri::command]
pub fn browser_automation_control(
    webview: tauri::Webview,
    view_id: String,
    generation: u64,
    op: String,
) -> Result<crate::browser_automation::types::AutomationState, String> {
    automation()
        .control(browser_caller(&webview)?, &view_id, generation, &op)
        .map_err(code)
}

#[tauri::command]
pub fn browser_automation_decide(
    webview: tauri::Webview,
    approval_id: String,
    allow: bool,
) -> Result<(), String> {
    automation()
        .decide(browser_caller(&webview)?, &approval_id, allow)
        .map_err(code)
}

#[tauri::command]
pub fn browser_automation_windows(
    webview: tauri::Webview,
    root: String,
    tab_id: Option<String>,
    op: Option<String>,
) -> Result<Vec<serde_json::Value>, String> {
    use tauri::Manager;
    let owner = browser_caller(&webview)?;
    let host = automation();
    let rows = host.popup_list(owner, &root);
    if let Some(op) = op {
        let tab = tab_id.ok_or("VIEW_GONE")?;
        if !rows.iter().any(|row| row["tabId"] == tab) {
            return Err("VIEW_GONE".into());
        }
        let app = webview.app_handle();
        let native = tab != root && host.popup_owner(&tab) == Some((owner.into(), root.clone()));
        let label = if native {
            format!("resource-browser-{tab}")
        } else {
            owner.to_owned()
        };
        let window = app.get_window(&label).ok_or("VIEW_GONE")?;
        match op.as_str() {
            "focus" => {
                let _ = window.unminimize();
                window.set_focus().map_err(|_| "VIEW_GONE")?;
                host.focus_target(owner, &tab).map_err(code)?;
            }
            "close" if native => window.close().map_err(|_| "VIEW_GONE")?,
            "revoke" => {
                for row in rows.iter().filter(|r| r["active"] == true) {
                    host.control(
                        owner,
                        row["windowId"].as_str().ok_or("VIEW_GONE")?,
                        row["generation"].as_u64().ok_or("VIEW_GONE")?,
                        "takeover",
                    )
                    .map_err(code)?;
                }
            }
            _ => return Err("ACTION_DENIED".into()),
        }
    }
    Ok(host.popup_list(owner, &root))
}

// The local toolbar can only stop its own grant or bring the owner forward.
// The external document has a different webview label, even on the same window.
#[tauri::command]
pub fn browser_popup_control(
    webview: tauri::Webview,
    op: String,
) -> Result<serde_json::Value, String> {
    use tauri::Manager;
    let tab = webview
        .label()
        .strip_prefix("popup-controls-")
        .ok_or("ACTION_DENIED")?;
    if webview.window_ref().label() != format!("resource-browser-{tab}") {
        return Err("ACTION_DENIED".into());
    }
    let (owner, root) = automation().popup_owner(tab).ok_or("VIEW_GONE")?;
    let state = automation().state(&owner, tab);
    match op.as_str() {
        "pause" | "takeover" => {
            automation()
                .control(
                    &owner,
                    state.view_id.as_deref().ok_or("VIEW_GONE")?,
                    state.generation,
                    &op,
                )
                .map_err(code)?;
        }
        "owner" => {
            use tauri::Emitter;
            let window = webview.app_handle().get_window(&owner).ok_or("VIEW_GONE")?;
            let _ = webview.app_handle().emit_to(
                owner.as_str(),
                "side-browser://show-controls",
                serde_json::json!({"root":root, "tabId":tab}),
            );
            let _ = window.unminimize();
            window.set_focus().map_err(|_| "VIEW_GONE")?;
        }
        "state" => {}
        _ => return Err("ACTION_DENIED".into()),
    }
    let current = automation().state(&owner, tab);
    Ok(
        serde_json::json!({"mode":current.mode,"pause":current.can_pause,"takeover":current.can_takeover}),
    )
}

#[cfg(test)]
mod browser_automation_command_tests {
    use super::*;

    #[test]
    fn only_the_app_webview_may_control_a_multi_webview_window() {
        let session = session_window_label("demo").unwrap();
        for parent in [MAIN_WINDOW_LABEL, session.as_str()] {
            assert_eq!(browser_ui_label(parent, parent).unwrap(), parent);
            assert_eq!(
                browser_ui_label("resource-browser-tab1", parent).unwrap_err(),
                "ACTION_DENIED"
            );
        }
        assert!(browser_ui_label("main", &session).is_err());
        assert!(browser_ui_label(&session, "main").is_err());
        assert!(browser_ui_label("resource-browser-tab1", "resource-browser-tab1").is_err());
    }
}
