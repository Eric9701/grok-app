//! Ledger operations shared by the UI commands and the loopback API.

use rusqlite::Connection;

use super::model::*;
use super::policy::{self, RunEndKind};
use super::prompt;
use super::store;

const TITLE_MAX: usize = 200;
const BODY_MAX: usize = 20_000;
const COMMENT_MAX: usize = 8_000;

pub fn list_projects(conn: &Connection) -> Result<Vec<Project>, String> {
    store::list_projects(conn)
}

pub fn create_project(conn: &Connection, input: ProjectInput) -> Result<Project, String> {
    let name = require_name(&input.name)?;
    let cwd = absolute_cwd(&input.cwd)?;
    let now = now_ms();
    let project = Project {
        id: new_id(),
        name,
        description: clip(&input.description, BODY_MAX),
        cwd,
        created_at_ms: now,
        updated_at_ms: now,
    };
    store::insert_project(conn, &project)?;
    Ok(project)
}

pub fn update_project(conn: &Connection, patch: ProjectPatch) -> Result<Project, String> {
    let Some(mut project) = store::get_project(conn, patch.id.trim())? else {
        return Err("not_found".into());
    };
    if let Some(name) = patch.name {
        project.name = require_name(&name)?;
    }
    if let Some(description) = patch.description {
        project.description = clip(&description, BODY_MAX);
    }
    if let Some(cwd) = patch.cwd {
        project.cwd = absolute_cwd(&cwd)?;
    }
    project.updated_at_ms = now_ms();
    store::update_project(conn, &project)?;
    Ok(project)
}

pub fn list_agents(conn: &Connection) -> Result<Vec<Agent>, String> {
    let mut agents = store::list_agents(conn)?;
    agents.insert(0, human_agent());
    Ok(agents)
}

pub fn save_agent(conn: &Connection, input: AgentInput) -> Result<Agent, String> {
    let name = require_name(&input.name)?;
    let now = now_ms();
    let max_concurrent = policy::clamp_concurrent(input.max_concurrent.unwrap_or(1));
    let instructions = clip(&input.instructions, COMMENT_MAX);
    let runtime_profile_id = input.runtime_profile_id.trim().to_string();
    let model = clip(&input.model, 200);
    if let Some(id) = input
        .id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        if id == HUMAN_ID {
            return Err("not_found".into());
        }
        let Some(mut agent) = store::get_agent(conn, id)? else {
            return Err("not_found".into());
        };
        agent.name = name;
        agent.instructions = instructions;
        agent.runtime_profile_id = runtime_profile_id;
        agent.model = model;
        agent.max_concurrent = max_concurrent;
        agent.updated_at_ms = now;
        store::update_agent(conn, &agent)?;
        return Ok(agent);
    }
    let agent = Agent {
        id: new_id(),
        name,
        instructions,
        runtime_profile_id,
        model,
        max_concurrent,
        created_at_ms: now,
        updated_at_ms: now,
    };
    store::insert_agent(conn, &agent)?;
    Ok(agent)
}

pub fn list_issues(conn: &Connection, query: &IssueQuery) -> Result<Vec<IssueSummary>, String> {
    let status = query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(status) = status {
        if !valid_status(status) {
            return Err("invalid_status".into());
        }
    }
    let assignee = query
        .assignee_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let project = query
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let category = query
        .category_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(category) = category {
        if store::get_category(conn, category)?.is_none() {
            return Err("invalid_category".into());
        }
    }
    let issues = store::list_issues(
        conn,
        if query.unscoped { None } else { project },
        query.unscoped,
        status,
        assignee,
        category,
    )?;
    let ids: Vec<String> = issues.iter().map(|issue| issue.id.clone()).collect();
    let runs = store::latest_runs(conn, &ids)?;
    Ok(issues
        .into_iter()
        .map(|issue| {
            let latest_run = runs.iter().find(|run| run.issue_id == issue.id).cloned();
            IssueSummary { issue, latest_run }
        })
        .collect())
}

pub fn get_issue(conn: &Connection, id_or_key: &str) -> Result<IssueDetail, String> {
    detail(conn, id_or_key)
}

pub fn create_issue(conn: &Connection, input: IssueInput) -> Result<IssueWrite, String> {
    let title = require_name(&input.title)?;
    let key = policy::title_key(&title);
    let description = clip(&input.description, BODY_MAX);
    let status = input.status.as_deref().unwrap_or("todo").trim();
    if !valid_status(status) {
        return Err("invalid_status".into());
    }
    let priority = input.priority.as_deref().unwrap_or("none").trim();
    if !valid_priority(priority) {
        return Err("invalid_priority".into());
    }
    let category_id = blank_to_none(input.category_id.as_deref())
        .unwrap_or_else(|| OTHER_CATEGORY_ID.to_string());
    if store::get_category(conn, &category_id)?.is_none() {
        return Err("invalid_category".into());
    }
    let project_id = blank_to_none(input.project_id.as_deref());
    if let Some(project_id) = project_id.as_deref() {
        if store::get_project(conn, project_id)?.is_none() {
            return Err("not_found".into());
        }
    }
    let assignee_id = normalize_assignee(conn, input.assignee_id.as_deref())?;
    let token = blank_to_none(input.client_token.as_deref()).map(|t| clip(&t, 128));
    let _ = input.actor;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    if let Some(token) = token.as_deref() {
        if let Some(existing) = store::find_by_token(&tx, token)? {
            let issue = detail(&tx, &existing.id)?;
            return Ok(IssueWrite {
                issue,
                reused: true,
                run_id: None,
            });
        }
    }
    if !input.allow_duplicate {
        if let Some(existing) = store::find_open_title(&tx, project_id.as_deref(), &key)? {
            let issue = detail(&tx, &existing.id)?;
            return Ok(IssueWrite {
                issue,
                reused: true,
                run_id: None,
            });
        }
    }
    let now = now_ms();
    let number = store::alloc_number(&tx)?;
    let issue = Issue {
        id: new_id(),
        number,
        key: issue_key(number),
        project_id,
        title,
        description,
        status: status.to_string(),
        assignee_id,
        priority: priority.to_string(),
        category_id,
        created_at_ms: now,
        updated_at_ms: now,
    };
    store::insert_issue(&tx, &issue, &key, token.as_deref())?;
    let run_id = enqueue_if_needed(&tx, &issue, input.start.unwrap_or(true))?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(IssueWrite {
        issue: detail(conn, &issue.id)?,
        reused: false,
        run_id,
    })
}

pub fn add_comment(conn: &Connection, input: CommentInput) -> Result<Comment, String> {
    let body = input.body.trim();
    if body.is_empty() {
        return Err("title_required".into());
    }
    let issue =
        store::get_issue(conn, input.issue_id.trim())?.ok_or_else(|| "not_found".to_string())?;
    let comment = Comment {
        id: new_id(),
        issue_id: issue.id,
        actor: actor_or(&input.actor, "user"),
        body: clip(body, COMMENT_MAX),
        created_at_ms: now_ms(),
    };
    store::insert_comment(conn, &comment)?;
    Ok(comment)
}

/// Writes the assistant transcript when this run did not already leave a comment.
///
/// A non-system comment at or after `since_ms` means the executor reported
/// through MCP. Those runs keep that comment and do not gain a second copy.
pub fn record_run_reply(
    conn: &Connection,
    issue_id: &str,
    actor: &str,
    body: &str,
    since_ms: i64,
) -> Result<bool, String> {
    let body = body.trim();
    if body.is_empty() {
        return Ok(false);
    }
    let comments = store::list_comments(conn, issue_id.trim())?;
    if comments
        .iter()
        .any(|comment| comment.created_at_ms >= since_ms && comment.actor != "system")
    {
        return Ok(false);
    }
    add_comment(
        conn,
        CommentInput {
            issue_id: issue_id.trim().to_string(),
            body: body.to_string(),
            actor: Some(actor.trim().to_string()),
        },
    )?;
    Ok(true)
}

pub fn assign_issue(conn: &Connection, input: AssignInput) -> Result<IssueWrite, String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let issue =
        store::get_issue(&tx, input.issue_id.trim())?.ok_or_else(|| "not_found".to_string())?;
    let assignee_id = normalize_assignee(&tx, input.assignee_id.as_deref())?;
    let mut next = issue.clone();
    next.assignee_id = assignee_id;
    next.updated_at_ms = now_ms();
    store::set_issue_fields(
        &tx,
        &next.id,
        &next.status,
        next.assignee_id.as_deref(),
        next.updated_at_ms,
    )?;
    let run_id = enqueue_if_needed(&tx, &next, input.start.unwrap_or(true))?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(IssueWrite {
        issue: detail(conn, &next.id)?,
        reused: false,
        run_id,
    })
}

/// Move an issue to another project, or clear the link. Does not queue a run.
pub fn set_issue_project(conn: &Connection, input: ProjectLinkInput) -> Result<IssueWrite, String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let issue =
        store::get_issue(&tx, input.issue_id.trim())?.ok_or_else(|| "not_found".to_string())?;
    let project_id = blank_to_none(input.project_id.as_deref());
    if let Some(project_id) = project_id.as_deref() {
        if store::get_project(&tx, project_id)?.is_none() {
            return Err("not_found".into());
        }
    }
    if issue.project_id.as_deref() == project_id.as_deref() {
        let current = detail(&tx, &issue.id)?;
        return Ok(IssueWrite {
            issue: current,
            reused: false,
            run_id: None,
        });
    }
    if !closed_status(&issue.status) {
        if let Some(existing) =
            store::find_open_title(&tx, project_id.as_deref(), &policy::title_key(&issue.title))?
        {
            if existing.id != issue.id {
                return Err("duplicate_title".into());
            }
        }
    }
    let now = now_ms();
    store::set_issue_project(&tx, &issue.id, project_id.as_deref(), now)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(IssueWrite {
        issue: detail(conn, &issue.id)?,
        reused: false,
        run_id: None,
    })
}

pub fn list_categories(conn: &Connection) -> Result<Vec<Category>, String> {
    store::list_categories(conn)
}

pub fn create_category(conn: &Connection, input: CategoryInput) -> Result<Category, String> {
    let name = require_name(&input.name)?;
    let swatch = match input.swatch.as_deref() {
        Some(swatch) => require_swatch(swatch)?,
        None => unused_swatch(conn)?,
    };
    let now = now_ms();
    let category = Category {
        id: new_id(),
        name,
        sort_order: store::next_category_order(conn)?,
        swatch,
        created_at_ms: now,
        updated_at_ms: now,
    };
    store::insert_category(conn, &category)?;
    Ok(category)
}

pub fn update_category(conn: &Connection, patch: CategoryPatch) -> Result<Category, String> {
    let id = patch.id.trim();
    let Some(mut category) = store::get_category(conn, id)? else {
        return Err("not_found".into());
    };
    if let Some(name) = patch.name {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            if builtin_category_label(id).is_none() {
                return Err("title_required".into());
            }
            category.name.clear();
        } else {
            category.name = clip(trimmed, TITLE_MAX);
        }
    }
    if let Some(swatch) = patch.swatch {
        category.swatch = require_swatch(&swatch)?;
    }
    if let Some(order) = patch.sort_order {
        category.sort_order = order;
    }
    category.updated_at_ms = now_ms();
    store::update_category(conn, &category)?;
    if let Some(direction) = blank_to_none(patch.direction.as_deref()) {
        store::move_category(conn, id, &direction)?;
    }
    store::get_category(conn, id)?.ok_or_else(|| "not_found".to_string())
}

pub fn delete_category(conn: &Connection, id: &str) -> Result<(), String> {
    let id = id.trim();
    if id == OTHER_CATEGORY_ID {
        return Err("category_protected".into());
    }
    if store::get_category(conn, id)?.is_none() {
        return Err("not_found".into());
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    store::reassign_issues_category(&tx, id, OTHER_CATEGORY_ID)?;
    store::delete_category(&tx, id)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// Change one issue's category. This does not queue a run or write a comment.
pub fn set_issue_category(
    conn: &Connection,
    input: CategoryLinkInput,
) -> Result<IssueWrite, String> {
    let category_id = input.category_id.trim();
    if category_id.is_empty() || store::get_category(conn, category_id)?.is_none() {
        return Err("invalid_category".into());
    }
    let issue =
        store::get_issue(conn, input.issue_id.trim())?.ok_or_else(|| "not_found".to_string())?;
    if issue.category_id != category_id {
        store::set_issue_category(conn, &issue.id, category_id, now_ms())?;
    }
    Ok(IssueWrite {
        issue: detail(conn, &issue.id)?,
        reused: false,
        run_id: None,
    })
}

pub fn set_status(conn: &Connection, input: StatusInput) -> Result<IssueWrite, String> {
    let status = input.status.trim();
    if !valid_status(status) {
        return Err("invalid_status".into());
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let issue =
        store::get_issue(&tx, input.issue_id.trim())?.ok_or_else(|| "not_found".to_string())?;
    let mut next = issue.clone();
    next.status = status.to_string();
    next.updated_at_ms = now_ms();
    store::set_issue_fields(
        &tx,
        &next.id,
        &next.status,
        next.assignee_id.as_deref(),
        next.updated_at_ms,
    )?;
    let run_id = enqueue_if_needed(&tx, &next, input.start.unwrap_or(true))?;
    tx.commit().map_err(|e| e.to_string())?;
    let _ = input.actor;
    Ok(IssueWrite {
        issue: detail(conn, &next.id)?,
        reused: false,
        run_id,
    })
}

pub fn cancel_run(conn: &Connection, run_id: &str) -> Result<Run, String> {
    let Some(mut run) = store::get_run(conn, run_id.trim())? else {
        return Err("not_found".into());
    };
    if !policy::active_run(&run.status) {
        return Err("already_finished".into());
    }
    if run.status == "queued" {
        run.status = "cancelled".into();
        run.finished_at_ms = Some(now_ms());
        store::save_run(conn, &run)?;
        if let Some(issue) = store::get_issue(conn, &run.issue_id)? {
            if let Some(status) =
                policy::issue_status_after_run(&issue.status, RunEndKind::Cancelled)
            {
                store::set_issue_fields(
                    conn,
                    &issue.id,
                    status,
                    issue.assignee_id.as_deref(),
                    now_ms(),
                )?;
            }
        }
    }
    Ok(run)
}

/// Claim queued runs up to each agent's free slots and mark the issue in progress.
pub fn claim_available(conn: &Connection) -> Result<Vec<RunSpec>, String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let agents = store::list_agents(&tx)?;
    let mut specs = Vec::new();
    for agent in agents {
        let active = store::active_count(&tx, &agent.id)?;
        let room = agent.max_concurrent.saturating_sub(active);
        if room <= 0 {
            continue;
        }
        let queued = store::queued_for_agent(&tx, &agent.id, room)?;
        for mut run in queued {
            let Some(issue) = store::get_issue(&tx, &run.issue_id)? else {
                run.status = "failed".into();
                run.failure_reason = Some("not_found".into());
                run.finished_at_ms = Some(now_ms());
                store::save_run(&tx, &run)?;
                continue;
            };
            let now = now_ms();
            run.status = "claimed".into();
            run.started_at_ms = Some(now);
            store::save_run(&tx, &run)?;
            store::set_issue_fields(
                &tx,
                &issue.id,
                "in_progress",
                issue.assignee_id.as_deref(),
                now,
            )?;
            let project = match issue.project_id.as_deref() {
                Some(id) => store::get_project(&tx, id)?,
                None => None,
            };
            let comments = store::list_comments(&tx, &issue.id)?;
            let mut claimed_issue = issue.clone();
            claimed_issue.status = "in_progress".into();
            let category_label = match store::get_category(&tx, &claimed_issue.category_id)? {
                Some(category) => category_prompt_label(&category),
                None => claimed_issue.category_id.clone(),
            };
            let has_wiki = crate::feature_mask::wiki_allowed()
                && crate::store::load_settings()
                    .wiki_libraries
                    .iter()
                    .any(|library| library.agent_default && !library.path.trim().is_empty());
            specs.push(RunSpec {
                run_id: run.id,
                issue_id: claimed_issue.id.clone(),
                agent_id: agent.id.clone(),
                profile_id: agent.runtime_profile_id.clone(),
                model: agent.model.clone(),
                cwd: project.as_ref().map(|p| p.cwd.clone()).unwrap_or_default(),
                prompt: prompt::execution_prompt(
                    project.as_ref(),
                    &claimed_issue,
                    &comments,
                    &agent,
                    &category_label,
                    has_wiki,
                ),
            });
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(specs)
}

pub fn mark_running(conn: &Connection, run_id: &str) -> Result<(), String> {
    let Some(mut run) = store::get_run(conn, run_id)? else {
        return Err("not_found".into());
    };
    if run.status == "claimed" {
        run.status = "running".into();
        store::save_run(conn, &run)?;
    }
    Ok(())
}

pub fn finish_run(
    conn: &Connection,
    run_id: &str,
    end: RunEndKind,
    reason: &str,
    message: &str,
) -> Result<Option<RunNotice>, String> {
    let Some(mut run) = store::get_run(conn, run_id)? else {
        return Ok(None);
    };
    if !policy::active_run(&run.status) && run.status != "claimed" && run.status != "running" {
        return Ok(None);
    }
    let now = now_ms();
    match end {
        RunEndKind::Completed => {
            run.status = "completed".into();
            run.error = None;
            run.failure_reason = None;
        }
        RunEndKind::Failed => {
            run.status = "failed".into();
            run.failure_reason = Some(reason.to_string());
            run.error = Some(clip(message, 500));
        }
        RunEndKind::Cancelled => {
            run.status = "cancelled".into();
            run.failure_reason = Some("cancelled".into());
        }
    }
    run.finished_at_ms = Some(now);
    store::save_run(conn, &run)?;
    let Some(issue) = store::get_issue(conn, &run.issue_id)? else {
        return Ok(None);
    };
    if let Some(status) = policy::issue_status_after_run(&issue.status, end) {
        store::set_issue_fields(conn, &issue.id, status, issue.assignee_id.as_deref(), now)?;
    }
    if end == RunEndKind::Failed {
        let body = format!("运行失败（{reason}）：{}", clip(message, 500));
        store::insert_comment(
            conn,
            &Comment {
                id: new_id(),
                issue_id: issue.id.clone(),
                actor: "system".into(),
                body,
                created_at_ms: now,
            },
        )?;
    }
    let outcome = match end {
        RunEndKind::Completed => "completed",
        RunEndKind::Failed => "failed",
        RunEndKind::Cancelled => "cancelled",
    };
    Ok(Some(RunNotice {
        issue_id: issue.id,
        key: issue.key,
        title: issue.title,
        outcome: outcome.into(),
        reason: reason.to_string(),
    }))
}

pub fn fail_restored(conn: &Connection) -> Result<(), String> {
    let runs = store::inflight_runs(conn)?;
    for run in runs {
        finish_run(
            conn,
            &run.id,
            RunEndKind::Failed,
            "host_restarted",
            "宿主已重启，这次运行没有续上。",
        )?;
    }
    Ok(())
}

fn enqueue_if_needed(
    conn: &Connection,
    issue: &Issue,
    start: bool,
) -> Result<Option<String>, String> {
    let active = store::has_active_run(conn, &issue.id)?;
    if !policy::should_enqueue(&issue.status, issue.assignee_id.as_deref(), start, active) {
        return Ok(None);
    }
    let Some(agent_id) = issue.assignee_id.clone() else {
        return Ok(None);
    };
    let run = Run {
        id: new_id(),
        issue_id: issue.id.clone(),
        agent_id,
        status: "queued".into(),
        error: None,
        failure_reason: None,
        created_at_ms: now_ms(),
        started_at_ms: None,
        finished_at_ms: None,
    };
    let id = run.id.clone();
    store::insert_run(conn, &run)?;
    Ok(Some(id))
}

fn detail(conn: &Connection, id_or_key: &str) -> Result<IssueDetail, String> {
    let issue = store::get_issue(conn, id_or_key)?.ok_or_else(|| "not_found".to_string())?;
    let comments = store::list_comments(conn, &issue.id)?;
    let runs = store::list_runs(conn, &issue.id)?;
    Ok(IssueDetail {
        issue,
        comments,
        runs,
    })
}

fn normalize_assignee(conn: &Connection, raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(id) = blank_to_none(raw) else {
        return Ok(None);
    };
    if id == HUMAN_ID {
        return Ok(Some(id));
    }
    if store::get_agent(conn, &id)?.is_none() {
        return Err("not_found".into());
    }
    Ok(Some(id))
}

fn human_agent() -> Agent {
    Agent {
        id: HUMAN_ID.into(),
        name: String::new(),
        instructions: String::new(),
        runtime_profile_id: String::new(),
        model: String::new(),
        max_concurrent: 1,
        created_at_ms: 0,
        updated_at_ms: 0,
    }
}

fn actor_or(actor: &Option<String>, default: &str) -> String {
    blank_to_none(actor.as_deref()).unwrap_or_else(|| default.to_string())
}

fn blank_to_none(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn require_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("title_required".into());
    }
    Ok(clip(name, TITLE_MAX))
}

fn absolute_cwd(raw: &str) -> Result<String, String> {
    let cwd = raw.trim();
    if cwd.is_empty() {
        return Ok(String::new());
    }
    if !std::path::Path::new(cwd).is_absolute() {
        return Err("cwd_not_absolute".into());
    }
    Ok(cwd.to_string())
}

fn require_swatch(raw: &str) -> Result<String, String> {
    let swatch = raw.trim();
    if !valid_swatch(swatch) {
        return Err("invalid_category".into());
    }
    Ok(swatch.to_string())
}

fn unused_swatch(conn: &Connection) -> Result<String, String> {
    let categories = store::list_categories(conn)?;
    if let Some(swatch) = CATEGORY_SWATCHES
        .iter()
        .copied()
        .find(|swatch| categories.iter().all(|category| category.swatch != *swatch))
    {
        return Ok(swatch.to_string());
    }
    let index = categories.len() % CATEGORY_SWATCHES.len().max(1);
    Ok(CATEGORY_SWATCHES[index].to_string())
}

fn clip(raw: &str, max_chars: usize) -> String {
    raw.trim().chars().take(max_chars).collect()
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Keep(std::path::PathBuf);
    impl Keep {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "issue-board-test-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn conn(&self) -> Connection {
            store::open(&self.0.join("t.sqlite")).unwrap()
        }
    }
    impl Drop for Keep {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn project(conn: &Connection, cwd: &str) -> Project {
        create_project(
            conn,
            ProjectInput {
                name: "站点".into(),
                description: "边界".into(),
                cwd: cwd.into(),
            },
        )
        .unwrap()
    }

    #[test]
    fn duplicate_title_and_token_reuse_without_a_second_row() {
        let keep = Keep::new();
        let conn = keep.conn();
        let cwd = if cfg!(windows) {
            "C:\\work\\site"
        } else {
            "/work/site"
        };
        let project = project(&conn, cwd);
        let agent = save_agent(
            &conn,
            AgentInput {
                id: None,
                name: "修复".into(),
                instructions: String::new(),
                runtime_profile_id: String::new(),
                model: String::new(),
                max_concurrent: Some(1),
            },
        )
        .unwrap();
        let first = create_issue(
            &conn,
            IssueInput {
                project_id: Some(project.id.clone()),
                title: "Fix  login".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: None,
                assignee_id: Some(agent.id.clone()),
                start: Some(true),
                client_token: Some("c1".into()),
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        assert!(!first.reused);
        assert!(first.run_id.is_some());
        let again = create_issue(
            &conn,
            IssueInput {
                project_id: Some(project.id.clone()),
                title: "fix login".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: None,
                assignee_id: None,
                start: Some(true),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        assert!(again.reused);
        assert_eq!(again.issue.issue.id, first.issue.issue.id);
        assert!(again.run_id.is_none());
        let token = create_issue(
            &conn,
            IssueInput {
                project_id: Some(project.id),
                title: "Other".into(),
                description: String::new(),
                status: None,
                priority: None,
                category_id: None,
                assignee_id: None,
                start: None,
                client_token: Some("c1".into()),
                allow_duplicate: true,
                actor: None,
            },
        )
        .unwrap();
        assert!(token.reused);
        assert_eq!(token.issue.issue.id, first.issue.issue.id);
    }

    #[test]
    fn backlog_assign_does_not_queue_and_completion_keeps_status() {
        let keep = Keep::new();
        let conn = keep.conn();
        let agent = save_agent(
            &conn,
            AgentInput {
                id: None,
                name: "修复".into(),
                instructions: String::new(),
                runtime_profile_id: String::new(),
                model: String::new(),
                max_concurrent: Some(1),
            },
        )
        .unwrap();
        let created = create_issue(
            &conn,
            IssueInput {
                project_id: None,
                title: "等待".into(),
                description: String::new(),
                status: Some("backlog".into()),
                priority: None,
                category_id: None,
                assignee_id: Some(agent.id.clone()),
                start: Some(true),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        assert!(created.run_id.is_none());
        let assigned = assign_issue(
            &conn,
            AssignInput {
                issue_id: created.issue.issue.id.clone(),
                assignee_id: Some(agent.id.clone()),
                start: Some(false),
            },
        )
        .unwrap();
        assert!(assigned.run_id.is_none());
        let started = set_status(
            &conn,
            StatusInput {
                issue_id: created.issue.issue.id.clone(),
                status: "todo".into(),
                start: Some(true),
                actor: None,
            },
        )
        .unwrap();
        let run_id = started.run_id.expect("queued");
        let specs = claim_available(&conn).unwrap();
        assert_eq!(specs.len(), 1);
        let notice = finish_run(&conn, &run_id, RunEndKind::Completed, "", "")
            .unwrap()
            .expect("notice");
        assert_eq!(notice.outcome, "completed");
        assert_eq!(notice.title, "等待");
        assert_eq!(notice.key, created.issue.issue.key);
        assert!(finish_run(&conn, &run_id, RunEndKind::Completed, "", "")
            .unwrap()
            .is_none());
        let after = get_issue(&conn, &created.issue.issue.id).unwrap();
        assert_eq!(after.issue.status, "in_progress");
        assert_eq!(after.runs[0].status, "completed");
        let second = assign_issue(
            &conn,
            AssignInput {
                issue_id: created.issue.issue.id.clone(),
                assignee_id: Some(agent.id),
                start: Some(true),
            },
        )
        .unwrap();
        assert!(second.run_id.is_some());
        let held = claim_available(&conn).unwrap();
        assert_eq!(held.len(), 1);
        assert!(claim_available(&conn).unwrap().is_empty());
    }

    #[test]
    fn relative_cwd_is_rejected() {
        let keep = Keep::new();
        let conn = keep.conn();
        let err = create_project(
            &conn,
            ProjectInput {
                name: "相对".into(),
                description: String::new(),
                cwd: "relative/path".into(),
            },
        )
        .unwrap_err();
        assert_eq!(err, "cwd_not_absolute");
    }

    #[test]
    fn host_restart_blocks_the_issue() {
        let keep = Keep::new();
        let conn = keep.conn();
        let agent = save_agent(
            &conn,
            AgentInput {
                id: None,
                name: "修复".into(),
                instructions: String::new(),
                runtime_profile_id: String::new(),
                model: String::new(),
                max_concurrent: None,
            },
        )
        .unwrap();
        let created = create_issue(
            &conn,
            IssueInput {
                project_id: None,
                title: "进行中".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: None,
                assignee_id: Some(agent.id),
                start: Some(true),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        let _ = claim_available(&conn).unwrap();
        fail_restored(&conn).unwrap();
        let after = get_issue(&conn, &created.issue.issue.id).unwrap();
        assert_eq!(after.issue.status, "blocked");
        assert_eq!(
            after.runs[0].failure_reason.as_deref(),
            Some("host_restarted")
        );
        assert!(after
            .comments
            .iter()
            .any(|c| c.body.contains("host_restarted")));
    }

    #[test]
    fn projects_stay_separate_and_a_second_issue_stays_queued() {
        let keep = Keep::new();
        let conn = keep.conn();
        let cwd = if cfg!(windows) {
            "C:\\work\\site"
        } else {
            "/work/site"
        };
        let left = project(&conn, cwd);
        let right = create_project(
            &conn,
            ProjectInput {
                name: "另一处".into(),
                description: String::new(),
                cwd: cwd.into(),
            },
        )
        .unwrap();
        let agent = save_agent(
            &conn,
            AgentInput {
                id: None,
                name: "修复".into(),
                instructions: String::new(),
                runtime_profile_id: String::new(),
                model: String::new(),
                max_concurrent: Some(1),
            },
        )
        .unwrap();
        let input = |project_id: String, title: &str| IssueInput {
            project_id: Some(project_id),
            title: title.into(),
            description: String::new(),
            status: Some("todo".into()),
            priority: None,
            category_id: None,
            assignee_id: Some(agent.id.clone()),
            start: Some(true),
            client_token: None,
            allow_duplicate: false,
            actor: None,
        };
        create_issue(&conn, input(left.id.clone(), "甲")).unwrap();
        create_issue(&conn, input(right.id.clone(), "乙")).unwrap();
        let left_rows = list_issues(
            &conn,
            &IssueQuery {
                project_id: Some(left.id.clone()),
                unscoped: false,
                status: None,
                assignee_id: None,
                category_id: None,
            },
        )
        .unwrap();
        let right_rows = list_issues(
            &conn,
            &IssueQuery {
                project_id: Some(right.id),
                unscoped: false,
                status: None,
                assignee_id: None,
                category_id: None,
            },
        )
        .unwrap();
        assert_eq!(left_rows.len(), 1);
        assert_eq!(right_rows.len(), 1);
        assert_ne!(left_rows[0].issue.id, right_rows[0].issue.id);
        let claimed = claim_available(&conn).unwrap();
        assert_eq!(claimed.len(), 1);
        assert!(claim_available(&conn).unwrap().is_empty());
        let queued = store::queued_for_agent(&conn, &agent.id, 10).unwrap();
        assert_eq!(queued.len(), 1);
    }

    #[test]
    fn moving_an_issue_changes_project_without_a_second_run() {
        let keep = Keep::new();
        let conn = keep.conn();
        let cwd = if cfg!(windows) {
            "C:\\work\\site"
        } else {
            "/work/site"
        };
        let left = project(&conn, cwd);
        let right = create_project(
            &conn,
            ProjectInput {
                name: "另一处".into(),
                description: String::new(),
                cwd: cwd.into(),
            },
        )
        .unwrap();
        let created = create_issue(
            &conn,
            IssueInput {
                project_id: Some(left.id.clone()),
                title: "搬迁".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: None,
                assignee_id: None,
                start: Some(false),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        let key = created.issue.issue.key.clone();
        let moved = set_issue_project(
            &conn,
            ProjectLinkInput {
                issue_id: key.clone(),
                project_id: Some(right.id.clone()),
            },
        )
        .unwrap();
        assert!(moved.run_id.is_none());
        assert_eq!(
            moved.issue.issue.project_id.as_deref(),
            Some(right.id.as_str())
        );
        assert_eq!(moved.issue.issue.key, key);
        let same = set_issue_project(
            &conn,
            ProjectLinkInput {
                issue_id: created.issue.issue.id.clone(),
                project_id: Some(right.id.clone()),
            },
        )
        .unwrap();
        assert_eq!(
            same.issue.issue.updated_at_ms,
            moved.issue.issue.updated_at_ms
        );
        create_issue(
            &conn,
            IssueInput {
                project_id: Some(left.id.clone()),
                title: "搬迁".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: None,
                assignee_id: None,
                start: Some(false),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        let blocked = set_issue_project(
            &conn,
            ProjectLinkInput {
                issue_id: created.issue.issue.id.clone(),
                project_id: Some(left.id),
            },
        );
        assert_eq!(blocked.unwrap_err(), "duplicate_title");
        let cleared = set_issue_project(
            &conn,
            ProjectLinkInput {
                issue_id: created.issue.issue.id,
                project_id: Some(String::new()),
            },
        )
        .unwrap();
        assert!(cleared.issue.issue.project_id.is_none());
        assert!(cleared.run_id.is_none());
    }

    #[test]
    fn agent_model_is_stored_and_handed_to_the_run() {
        let keep = Keep::new();
        let conn = keep.conn();
        let cwd = if cfg!(windows) {
            "C:\\work\\site"
        } else {
            "/work/site"
        };
        let project = project(&conn, cwd);
        let agent = save_agent(
            &conn,
            AgentInput {
                id: None,
                name: "分析".into(),
                instructions: String::new(),
                runtime_profile_id: String::new(),
                model: " grok-4.7 ".into(),
                max_concurrent: Some(1),
            },
        )
        .unwrap();
        assert_eq!(agent.model, "grok-4.7");
        create_issue(
            &conn,
            IssueInput {
                project_id: Some(project.id),
                title: "看模型".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: None,
                assignee_id: Some(agent.id.clone()),
                start: Some(true),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        let specs = claim_available(&conn).unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].model, "grok-4.7");
        let cleared = save_agent(
            &conn,
            AgentInput {
                id: Some(agent.id),
                name: "分析".into(),
                instructions: String::new(),
                runtime_profile_id: String::new(),
                model: String::new(),
                max_concurrent: Some(1),
            },
        )
        .unwrap();
        assert!(cleared.model.is_empty());
    }

    #[test]
    fn category_defaults_filters_and_does_not_start_a_run() {
        let keep = Keep::new();
        let conn = keep.conn();
        let cwd = if cfg!(windows) {
            "C:\\work\\site"
        } else {
            "/work/site"
        };
        let project = project(&conn, cwd);
        let created = create_issue(
            &conn,
            IssueInput {
                project_id: Some(project.id.clone()),
                title: "没写分类".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: None,
                assignee_id: None,
                start: Some(false),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        assert_eq!(created.issue.issue.category_id, OTHER_CATEGORY_ID);
        assert!(created.run_id.is_none());
        assert!(create_issue(
            &conn,
            IssueInput {
                project_id: Some(project.id.clone()),
                title: "坏分类".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: Some("missing".into()),
                assignee_id: None,
                start: Some(false),
                client_token: None,
                allow_duplicate: true,
                actor: None,
            },
        )
        .unwrap_err()
        .contains("invalid_category"));
        let bug = create_issue(
            &conn,
            IssueInput {
                project_id: Some(project.id),
                title: "登录坏了".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: Some("bugfix".into()),
                assignee_id: None,
                start: Some(false),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        let runs_before = store::list_runs(&conn, &bug.issue.issue.id).unwrap().len();
        let moved = set_issue_category(
            &conn,
            CategoryLinkInput {
                issue_id: bug.issue.issue.id.clone(),
                category_id: "design".into(),
            },
        )
        .unwrap();
        assert_eq!(moved.issue.issue.category_id, "design");
        assert_eq!(moved.issue.issue.status, "todo");
        assert!(moved.run_id.is_none());
        assert_eq!(
            store::list_runs(&conn, &bug.issue.issue.id).unwrap().len(),
            runs_before
        );
        let only_design = list_issues(
            &conn,
            &IssueQuery {
                project_id: None,
                unscoped: false,
                status: None,
                assignee_id: None,
                category_id: Some("design".into()),
            },
        )
        .unwrap();
        assert_eq!(only_design.len(), 1);
        assert_eq!(only_design[0].issue.id, bug.issue.issue.id);
        let extra = create_category(
            &conn,
            CategoryInput {
                name: "调研".into(),
                swatch: None,
            },
        )
        .unwrap();
        create_issue(
            &conn,
            IssueInput {
                project_id: None,
                title: "先调研".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: Some(extra.id.clone()),
                assignee_id: None,
                start: Some(false),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        delete_category(&conn, &extra.id).unwrap();
        let parked = list_issues(
            &conn,
            &IssueQuery {
                project_id: None,
                unscoped: false,
                status: None,
                assignee_id: None,
                category_id: Some(OTHER_CATEGORY_ID.into()),
            },
        )
        .unwrap();
        assert!(parked.iter().any(|row| row.issue.title == "先调研"));
        assert!(delete_category(&conn, OTHER_CATEGORY_ID)
            .unwrap_err()
            .contains("category_protected"));
    }

    #[test]
    fn finished_run_reply_is_kept_unless_the_executor_already_commented() {
        let keep = Keep::new();
        let conn = keep.conn();
        let created = create_issue(
            &conn,
            IssueInput {
                project_id: None,
                title: "审核".into(),
                description: String::new(),
                status: Some("todo".into()),
                priority: None,
                category_id: None,
                assignee_id: None,
                start: Some(false),
                client_token: None,
                allow_duplicate: false,
                actor: None,
            },
        )
        .unwrap();
        let id = created.issue.issue.id;
        let since = now_ms();
        add_comment(
            &conn,
            CommentInput {
                issue_id: id.clone(),
                body: "运行失败（model_rejected）：prompt_failed Invalid params".into(),
                actor: Some("system".into()),
            },
        )
        .unwrap();
        assert!(record_run_reply(&conn, &id, "Cursor", "可以合入", since).unwrap());
        let detail = get_issue(&conn, &id).unwrap();
        assert_eq!(detail.comments.len(), 2);
        let reply = detail
            .comments
            .iter()
            .find(|comment| comment.actor == "Cursor")
            .expect("reply");
        assert_eq!(reply.body, "可以合入");
        assert!(!record_run_reply(&conn, &id, "Cursor", "再写一遍", since).unwrap());
        assert_eq!(get_issue(&conn, &id).unwrap().comments.len(), 2);
        assert!(!record_run_reply(&conn, &id, "Cursor", "   ", since).unwrap());
    }
}
