//! Tauri commands for the issue ledger. They call the same functions as HTTP.

mod api;
mod db;
mod mcp;
mod model;
mod policy;
mod prompt;
mod run_log;
mod runner;
mod store;

pub use api::{
    add_comment, assign_issue, cancel_run, create_category, create_issue, create_project,
    delete_category, get_issue, list_agents, list_categories, list_issues, list_projects,
    record_run_reply, save_agent, set_issue_category, set_issue_project, set_status,
    update_category, update_project,
};
pub use mcp::{mcp_server_acp_entry, snippet, write_claude_config, McpSnippet, SERVER_NAME};
pub use model::*;
pub use run_log::{
    finish as finish_run_log, note as note_run, observe_permission, observe_stdout,
    read as read_run_log, LogStep,
};
pub use runner::{bind_app, fail, request_cancel, start, TaskExecutor};

pub use db::with_db as with_conn;
use db::with_db;

fn ensure_allowed() -> Result<(), String> {
    if crate::feature_mask::issue_board_allowed() {
        Ok(())
    } else {
        Err("forbidden".into())
    }
}

#[tauri::command]
pub fn issue_board_projects() -> Result<Vec<Project>, String> {
    ensure_allowed()?;
    with_db(list_projects)
}

#[tauri::command]
pub fn issue_board_project_create(input: ProjectInput) -> Result<Project, String> {
    ensure_allowed()?;
    with_db(|conn| create_project(conn, input))
}

#[tauri::command]
pub fn issue_board_project_update(input: ProjectPatch) -> Result<Project, String> {
    ensure_allowed()?;
    with_db(|conn| update_project(conn, input))
}

#[tauri::command]
pub fn issue_board_issues(query: IssueQuery) -> Result<Vec<IssueSummary>, String> {
    ensure_allowed()?;
    with_db(|conn| list_issues(conn, &query))
}

#[tauri::command]
pub fn issue_board_issue_get(id: String) -> Result<IssueDetail, String> {
    ensure_allowed()?;
    with_db(|conn| get_issue(conn, &id))
}

#[tauri::command]
pub fn issue_board_issue_create(input: IssueInput) -> Result<IssueWrite, String> {
    ensure_allowed()?;
    with_db(|conn| create_issue(conn, input))
}

#[tauri::command]
pub fn issue_board_comment(input: CommentInput) -> Result<Comment, String> {
    ensure_allowed()?;
    with_db(|conn| add_comment(conn, input))
}

#[tauri::command]
pub fn issue_board_assign(input: AssignInput) -> Result<IssueWrite, String> {
    ensure_allowed()?;
    with_db(|conn| assign_issue(conn, input))
}

#[tauri::command]
pub fn issue_board_issue_project(input: ProjectLinkInput) -> Result<IssueWrite, String> {
    ensure_allowed()?;
    with_db(|conn| set_issue_project(conn, input))
}

#[tauri::command]
pub fn issue_board_status(input: StatusInput) -> Result<IssueWrite, String> {
    ensure_allowed()?;
    with_db(|conn| set_status(conn, input))
}

#[tauri::command]
pub fn issue_board_categories() -> Result<Vec<Category>, String> {
    ensure_allowed()?;
    with_db(list_categories)
}

#[tauri::command]
pub fn issue_board_category_create(input: CategoryInput) -> Result<Category, String> {
    ensure_allowed()?;
    with_db(|conn| create_category(conn, input))
}

#[tauri::command]
pub fn issue_board_category_update(input: CategoryPatch) -> Result<Category, String> {
    ensure_allowed()?;
    with_db(|conn| update_category(conn, input))
}

#[tauri::command]
pub fn issue_board_category_delete(id: String) -> Result<(), String> {
    ensure_allowed()?;
    with_db(|conn| delete_category(conn, &id))
}

#[tauri::command]
pub fn issue_board_issue_category(input: CategoryLinkInput) -> Result<IssueWrite, String> {
    ensure_allowed()?;
    with_db(|conn| set_issue_category(conn, input))
}

#[tauri::command]
pub fn issue_board_agents() -> Result<Vec<Agent>, String> {
    ensure_allowed()?;
    with_db(list_agents)
}

#[tauri::command]
pub fn issue_board_agent_save(input: AgentInput) -> Result<Agent, String> {
    ensure_allowed()?;
    with_db(|conn| save_agent(conn, input))
}

#[tauri::command]
pub fn issue_board_run_log(id: String) -> Result<Vec<LogStep>, String> {
    ensure_allowed()?;
    Ok(read_run_log(&id))
}

#[tauri::command]
pub fn issue_board_cancel_run(id: String) -> Result<Run, String> {
    ensure_allowed()?;
    let run = with_db(|conn| cancel_run(conn, &id))?;
    if matches!(run.status.as_str(), "claimed" | "running") {
        request_cancel(&run.id);
    }
    Ok(run)
}

#[tauri::command]
pub fn issue_board_mcp_config() -> Result<McpSnippet, String> {
    ensure_allowed()?;
    snippet()
}

#[tauri::command]
pub async fn issue_board_mcp_status() -> Result<mcp::McpStatus, String> {
    tauri::async_runtime::spawn_blocking(mcp::probe)
        .await
        .map_err(|err| err.to_string())
}

/// Probe the server, then hand the current MCP set — including atlas-issues —
/// back to the open chat. A busy turn waits until it finishes.
#[tauri::command]
pub async fn issue_board_mcp_restart(
    app: tauri::AppHandle,
    mgr: tauri::State<'_, std::sync::Arc<crate::session_manager::SessionManager>>,
) -> Result<mcp::McpStatus, String> {
    let mut status = tauri::async_runtime::spawn_blocking(mcp::probe)
        .await
        .map_err(|err| err.to_string())?;
    if status.code == "ready" {
        status.live = mgr.apply_extensions_mcp_change(&app).await.to_string();
    }
    Ok(status)
}
