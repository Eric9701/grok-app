//! SQLite ledger under the app data directory. Callers pass a connection.

use rusqlite::{params, Connection, OptionalExtension};

use super::model::{
    issue_key, now_ms, Agent, Category, Comment, Issue, Project, Run, BUILTIN_CATEGORIES, HUMAN_ID,
};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS projects (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  cwd TEXT NOT NULL DEFAULT '',
  created_at_ms INTEGER NOT NULL,
  updated_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS agents (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  instructions TEXT NOT NULL DEFAULT '',
  runtime_profile_id TEXT NOT NULL DEFAULT '',
  model TEXT NOT NULL DEFAULT '',
  max_concurrent INTEGER NOT NULL DEFAULT 1,
  created_at_ms INTEGER NOT NULL,
  updated_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS issues (
  id TEXT PRIMARY KEY,
  number INTEGER NOT NULL UNIQUE,
  project_id TEXT,
  title TEXT NOT NULL,
  title_key TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL,
  assignee_id TEXT,
  priority TEXT NOT NULL DEFAULT 'none',
  category_id TEXT NOT NULL DEFAULT 'other',
  client_token TEXT UNIQUE,
  created_at_ms INTEGER NOT NULL,
  updated_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS comments (
  id TEXT PRIMARY KEY,
  issue_id TEXT NOT NULL,
  actor TEXT NOT NULL,
  body TEXT NOT NULL,
  created_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS runs (
  id TEXT PRIMARY KEY,
  issue_id TEXT NOT NULL,
  agent_id TEXT NOT NULL,
  status TEXT NOT NULL,
  error TEXT,
  failure_reason TEXT,
  created_at_ms INTEGER NOT NULL,
  started_at_ms INTEGER,
  finished_at_ms INTEGER
);
CREATE INDEX IF NOT EXISTS issues_project ON issues(project_id, status);
CREATE INDEX IF NOT EXISTS runs_agent ON runs(agent_id, status);
CREATE INDEX IF NOT EXISTS comments_issue ON comments(issue_id, created_at_ms);
"#;

pub fn open(path: &std::path::Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(3))
        .map_err(|e| e.to_string())?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| e.to_string())?;
    conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    ensure_agent_model(&conn)?;
    ensure_categories(&conn)?;
    Ok(conn)
}

fn ensure_agent_model(conn: &Connection) -> Result<(), String> {
    let has_model = {
        let mut stmt = conn
            .prepare("PRAGMA table_info(agents)")
            .map_err(|e| e.to_string())?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        names.iter().any(|name| name == "model")
    };
    if has_model {
        return Ok(());
    }
    conn.execute(
        "ALTER TABLE agents ADD COLUMN model TEXT NOT NULL DEFAULT ''",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn column_names(conn: &Connection, table: &str) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| e.to_string())?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(names)
}

fn ensure_categories(conn: &Connection) -> Result<(), String> {
    let names = column_names(conn, "issues")?;
    if !names.iter().any(|name| name == "category_id") {
        conn.execute(
            "ALTER TABLE issues ADD COLUMN category_id TEXT NOT NULL DEFAULT 'other'",
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS categories (
           id TEXT PRIMARY KEY,
           name TEXT NOT NULL DEFAULT '',
           sort_order INTEGER NOT NULL,
           swatch TEXT NOT NULL DEFAULT 'gray',
           created_at_ms INTEGER NOT NULL,
           updated_at_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS issues_category ON issues(category_id);",
    )
    .map_err(|e| e.to_string())?;
    seed_categories_once(conn)
}

fn seed_categories_once(conn: &Connection) -> Result<(), String> {
    let seeded: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key='categories_seeded'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if seeded.is_some() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO meta(key, value) VALUES('categories_seeded', '1')",
        [],
    )
    .map_err(|e| e.to_string())?;
    let now = now_ms();
    for (id, order, swatch) in BUILTIN_CATEGORIES {
        tx.execute(
            "INSERT INTO categories(id, name, sort_order, swatch, created_at_ms, updated_at_ms)
             VALUES(?1, '', ?2, ?3, ?4, ?4)",
            params![id, order, swatch, now],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn alloc_number(conn: &Connection) -> Result<i64, String> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES('next_number', '0') ON CONFLICT(key) DO NOTHING",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE meta SET value = CAST(value AS INTEGER) + 1 WHERE key = 'next_number'",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'next_number'",
        [],
        |row| row.get(0),
    )
    .map_err(|e| e.to_string())
}

pub fn insert_project(conn: &Connection, project: &Project) -> Result<(), String> {
    conn.execute(
        "INSERT INTO projects(id, name, description, cwd, created_at_ms, updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![project.id, project.name, project.description, project.cwd, project.created_at_ms, project.updated_at_ms],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn update_project(conn: &Connection, project: &Project) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE projects SET name=?2, description=?3, cwd=?4, updated_at_ms=?5 WHERE id=?1",
            params![
                project.id,
                project.name,
                project.description,
                project.cwd,
                project.updated_at_ms
            ],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("not_found".into());
    }
    Ok(())
}

pub fn list_projects(conn: &Connection) -> Result<Vec<Project>, String> {
    let mut stmt = conn
        .prepare("SELECT id, name, description, cwd, created_at_ms, updated_at_ms FROM projects ORDER BY name COLLATE NOCASE, id")
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], map_project).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_project(conn: &Connection, id: &str) -> Result<Option<Project>, String> {
    conn.query_row(
        "SELECT id, name, description, cwd, created_at_ms, updated_at_ms FROM projects WHERE id=?1",
        params![id],
        map_project,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn insert_agent(conn: &Connection, agent: &Agent) -> Result<(), String> {
    conn.execute(
        "INSERT INTO agents(id, name, instructions, runtime_profile_id, model, max_concurrent, created_at_ms, updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![agent.id, agent.name, agent.instructions, agent.runtime_profile_id, agent.model, agent.max_concurrent, agent.created_at_ms, agent.updated_at_ms],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn update_agent(conn: &Connection, agent: &Agent) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE agents SET name=?2, instructions=?3, runtime_profile_id=?4, model=?5, max_concurrent=?6, updated_at_ms=?7 WHERE id=?1",
            params![agent.id, agent.name, agent.instructions, agent.runtime_profile_id, agent.model, agent.max_concurrent, agent.updated_at_ms],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("not_found".into());
    }
    Ok(())
}

pub fn list_agents(conn: &Connection) -> Result<Vec<Agent>, String> {
    let mut stmt = conn
        .prepare("SELECT id, name, instructions, runtime_profile_id, model, max_concurrent, created_at_ms, updated_at_ms FROM agents ORDER BY name COLLATE NOCASE, id")
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], map_agent).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_agent(conn: &Connection, id: &str) -> Result<Option<Agent>, String> {
    if id == HUMAN_ID {
        return Ok(None);
    }
    conn.query_row(
        "SELECT id, name, instructions, runtime_profile_id, model, max_concurrent, created_at_ms, updated_at_ms FROM agents WHERE id=?1",
        params![id],
        map_agent,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn insert_issue(
    conn: &Connection,
    issue: &Issue,
    title_key: &str,
    client_token: Option<&str>,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO issues(id, number, project_id, title, title_key, description, status, assignee_id, priority, category_id, client_token, created_at_ms, updated_at_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
        params![
            issue.id,
            issue.number,
            issue.project_id,
            issue.title,
            title_key,
            issue.description,
            issue.status,
            issue.assignee_id,
            issue.priority,
            issue.category_id,
            client_token,
            issue.created_at_ms,
            issue.updated_at_ms
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn find_by_token(conn: &Connection, token: &str) -> Result<Option<Issue>, String> {
    conn.query_row(
        "SELECT id, number, project_id, title, description, status, assignee_id, priority, created_at_ms, updated_at_ms, category_id FROM issues WHERE client_token=?1",
        params![token],
        map_issue,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn find_open_title(
    conn: &Connection,
    project_id: Option<&str>,
    title_key: &str,
) -> Result<Option<Issue>, String> {
    let sql = "SELECT id, number, project_id, title, description, status, assignee_id, priority, created_at_ms, updated_at_ms, category_id
               FROM issues WHERE title_key=?1 AND status NOT IN ('done','cancelled') AND (
                 (?2 IS NULL AND project_id IS NULL) OR project_id=?2
               ) ORDER BY number LIMIT 1";
    conn.query_row(sql, params![title_key, project_id], map_issue)
        .optional()
        .map_err(|e| e.to_string())
}

pub fn get_issue(conn: &Connection, id_or_key: &str) -> Result<Option<Issue>, String> {
    let by_id = conn
        .query_row(
            "SELECT id, number, project_id, title, description, status, assignee_id, priority, created_at_ms, updated_at_ms, category_id FROM issues WHERE id=?1",
            params![id_or_key],
            map_issue,
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if by_id.is_some() {
        return Ok(by_id);
    }
    let key = id_or_key.trim();
    let number = key
        .strip_prefix('T')
        .or_else(|| key.strip_prefix('t'))
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|n| n.parse::<i64>().ok());
    let Some(number) = number else {
        return Ok(None);
    };
    conn.query_row(
        "SELECT id, number, project_id, title, description, status, assignee_id, priority, created_at_ms, updated_at_ms, category_id FROM issues WHERE number=?1",
        params![number],
        map_issue,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn list_issues(
    conn: &Connection,
    project_id: Option<&str>,
    unscoped: bool,
    status: Option<&str>,
    assignee_id: Option<&str>,
    category_id: Option<&str>,
) -> Result<Vec<Issue>, String> {
    let project = project_id.unwrap_or("");
    let status = status.unwrap_or("");
    let assignee = assignee_id.unwrap_or("");
    let category = category_id.unwrap_or("");
    let mut stmt = conn
        .prepare(
            "SELECT id, number, project_id, title, description, status, assignee_id, priority, created_at_ms, updated_at_ms, category_id
             FROM issues
             WHERE (?1 = '' OR project_id = ?1)
               AND (?2 = 0 OR project_id IS NULL)
               AND (?3 = '' OR status = ?3)
               AND (?4 = '' OR assignee_id = ?4)
               AND (?5 = '' OR category_id = ?5)
             ORDER BY number DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(
            params![
                project,
                if unscoped { 1 } else { 0 },
                status,
                assignee,
                category
            ],
            map_issue,
        )
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn set_issue_fields(
    conn: &Connection,
    id: &str,
    status: &str,
    assignee_id: Option<&str>,
    updated_at_ms: i64,
) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE issues SET status=?2, assignee_id=?3, updated_at_ms=?4 WHERE id=?1",
            params![id, status, assignee_id, updated_at_ms],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("not_found".into());
    }
    Ok(())
}

pub fn set_issue_category(
    conn: &Connection,
    id: &str,
    category_id: &str,
    updated_at_ms: i64,
) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE issues SET category_id=?2, updated_at_ms=?3 WHERE id=?1",
            params![id, category_id, updated_at_ms],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("not_found".into());
    }
    Ok(())
}

pub fn reassign_issues_category(
    conn: &Connection,
    from_id: &str,
    to_id: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE issues SET category_id=?2 WHERE category_id=?1",
        params![from_id, to_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn insert_category(conn: &Connection, category: &Category) -> Result<(), String> {
    conn.execute(
        "INSERT INTO categories(id, name, sort_order, swatch, created_at_ms, updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            category.id,
            category.name,
            category.sort_order,
            category.swatch,
            category.created_at_ms,
            category.updated_at_ms
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn update_category(conn: &Connection, category: &Category) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE categories SET name=?2, sort_order=?3, swatch=?4, updated_at_ms=?5 WHERE id=?1",
            params![
                category.id,
                category.name,
                category.sort_order,
                category.swatch,
                category.updated_at_ms
            ],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("not_found".into());
    }
    Ok(())
}

pub fn delete_category(conn: &Connection, id: &str) -> Result<(), String> {
    let n = conn
        .execute("DELETE FROM categories WHERE id=?1", params![id])
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("not_found".into());
    }
    Ok(())
}

pub fn get_category(conn: &Connection, id: &str) -> Result<Option<Category>, String> {
    conn.query_row(
        "SELECT id, name, sort_order, swatch, created_at_ms, updated_at_ms FROM categories WHERE id=?1",
        params![id],
        map_category,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn list_categories(conn: &Connection) -> Result<Vec<Category>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, sort_order, swatch, created_at_ms, updated_at_ms FROM categories ORDER BY sort_order, id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], map_category)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn next_category_order(conn: &Connection) -> Result<i64, String> {
    let max: Option<i64> = conn
        .query_row("SELECT MAX(sort_order) FROM categories", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(max.unwrap_or(0) + 1)
}

pub fn move_category(conn: &Connection, id: &str, direction: &str) -> Result<(), String> {
    let categories = list_categories(conn)?;
    let Some(index) = categories.iter().position(|category| category.id == id) else {
        return Err("not_found".into());
    };
    let neighbor = match direction {
        "up" if index > 0 => index - 1,
        "down" if index + 1 < categories.len() => index + 1,
        "up" | "down" => return Ok(()),
        _ => return Err("invalid_category".into()),
    };
    let current = &categories[index];
    let other = &categories[neighbor];
    let (current_order, other_order) = if current.sort_order != other.sort_order {
        (other.sort_order, current.sort_order)
    } else if direction == "up" {
        (other.sort_order - 1, other.sort_order)
    } else {
        (other.sort_order + 1, other.sort_order)
    };
    let now = now_ms();
    conn.execute(
        "UPDATE categories SET sort_order=?2, updated_at_ms=?3 WHERE id=?1",
        params![current.id, current_order, now],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE categories SET sort_order=?2, updated_at_ms=?3 WHERE id=?1",
        params![other.id, other_order, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_issue_project(
    conn: &Connection,
    id: &str,
    project_id: Option<&str>,
    updated_at_ms: i64,
) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE issues SET project_id=?2, updated_at_ms=?3 WHERE id=?1",
            params![id, project_id, updated_at_ms],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("not_found".into());
    }
    Ok(())
}

pub fn insert_comment(conn: &Connection, comment: &Comment) -> Result<(), String> {
    conn.execute(
        "INSERT INTO comments(id, issue_id, actor, body, created_at_ms) VALUES(?1,?2,?3,?4,?5)",
        params![
            comment.id,
            comment.issue_id,
            comment.actor,
            comment.body,
            comment.created_at_ms
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_comments(conn: &Connection, issue_id: &str) -> Result<Vec<Comment>, String> {
    let mut stmt = conn
        .prepare("SELECT id, issue_id, actor, body, created_at_ms FROM comments WHERE issue_id=?1 ORDER BY created_at_ms, id")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![issue_id], map_comment)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn insert_run(conn: &Connection, run: &Run) -> Result<(), String> {
    conn.execute(
        "INSERT INTO runs(id, issue_id, agent_id, status, error, failure_reason, created_at_ms, started_at_ms, finished_at_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            run.id,
            run.issue_id,
            run.agent_id,
            run.status,
            run.error,
            run.failure_reason,
            run.created_at_ms,
            run.started_at_ms,
            run.finished_at_ms
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_runs(conn: &Connection, issue_id: &str) -> Result<Vec<Run>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, issue_id, agent_id, status, error, failure_reason, created_at_ms, started_at_ms, finished_at_ms
             FROM runs WHERE issue_id=?1 ORDER BY created_at_ms DESC, id DESC LIMIT 20",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![issue_id], map_run)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn latest_runs(conn: &Connection, issue_ids: &[String]) -> Result<Vec<Run>, String> {
    if issue_ids.is_empty() {
        return Ok(Vec::new());
    }
    let marks = issue_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT id, issue_id, agent_id, status, error, failure_reason, created_at_ms, started_at_ms, finished_at_ms
         FROM runs WHERE issue_id IN ({marks}) ORDER BY created_at_ms DESC, id DESC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let params = rusqlite::params_from_iter(issue_ids.iter());
    let rows = stmt.query_map(params, map_run).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn has_active_run(conn: &Connection, issue_id: &str) -> Result<bool, String> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM runs WHERE issue_id=?1 AND status IN ('queued','claimed','running')",
            params![issue_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(n > 0)
}

pub fn active_count(conn: &Connection, agent_id: &str) -> Result<i64, String> {
    conn.query_row(
        "SELECT COUNT(*) FROM runs WHERE agent_id=?1 AND status IN ('claimed','running')",
        params![agent_id],
        |row| row.get(0),
    )
    .map_err(|e| e.to_string())
}

pub fn queued_for_agent(conn: &Connection, agent_id: &str, limit: i64) -> Result<Vec<Run>, String> {
    if limit <= 0 {
        return Ok(Vec::new());
    }
    let mut stmt = conn
        .prepare(
            "SELECT id, issue_id, agent_id, status, error, failure_reason, created_at_ms, started_at_ms, finished_at_ms
             FROM runs WHERE agent_id=?1 AND status='queued' ORDER BY created_at_ms, id LIMIT ?2",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![agent_id, limit], map_run)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_run(conn: &Connection, id: &str) -> Result<Option<Run>, String> {
    conn.query_row(
        "SELECT id, issue_id, agent_id, status, error, failure_reason, created_at_ms, started_at_ms, finished_at_ms FROM runs WHERE id=?1",
        params![id],
        map_run,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn save_run(conn: &Connection, run: &Run) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE runs SET status=?2, error=?3, failure_reason=?4, started_at_ms=?5, finished_at_ms=?6 WHERE id=?1",
            params![run.id, run.status, run.error, run.failure_reason, run.started_at_ms, run.finished_at_ms],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("not_found".into());
    }
    Ok(())
}

pub fn inflight_runs(conn: &Connection) -> Result<Vec<Run>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, issue_id, agent_id, status, error, failure_reason, created_at_ms, started_at_ms, finished_at_ms
             FROM runs WHERE status IN ('claimed','running')",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], map_run).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn map_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        cwd: row.get(3)?,
        created_at_ms: row.get(4)?,
        updated_at_ms: row.get(5)?,
    })
}

fn map_agent(row: &rusqlite::Row<'_>) -> rusqlite::Result<Agent> {
    Ok(Agent {
        id: row.get(0)?,
        name: row.get(1)?,
        instructions: row.get(2)?,
        runtime_profile_id: row.get(3)?,
        model: row.get(4)?,
        max_concurrent: row.get(5)?,
        created_at_ms: row.get(6)?,
        updated_at_ms: row.get(7)?,
    })
}

fn map_category(row: &rusqlite::Row<'_>) -> rusqlite::Result<Category> {
    Ok(Category {
        id: row.get(0)?,
        name: row.get(1)?,
        sort_order: row.get(2)?,
        swatch: row.get(3)?,
        created_at_ms: row.get(4)?,
        updated_at_ms: row.get(5)?,
    })
}

fn map_issue(row: &rusqlite::Row<'_>) -> rusqlite::Result<Issue> {
    let number: i64 = row.get(1)?;
    Ok(Issue {
        id: row.get(0)?,
        number,
        key: issue_key(number),
        project_id: row.get(2)?,
        title: row.get(3)?,
        description: row.get(4)?,
        status: row.get(5)?,
        assignee_id: row.get(6)?,
        priority: row.get(7)?,
        created_at_ms: row.get(8)?,
        updated_at_ms: row.get(9)?,
        category_id: row.get(10)?,
    })
}

fn map_comment(row: &rusqlite::Row<'_>) -> rusqlite::Result<Comment> {
    Ok(Comment {
        id: row.get(0)?,
        issue_id: row.get(1)?,
        actor: row.get(2)?,
        body: row.get(3)?,
        created_at_ms: row.get(4)?,
    })
}

fn map_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: row.get(0)?,
        issue_id: row.get(1)?,
        agent_id: row.get(2)?,
        status: row.get(3)?,
        error: row.get(4)?,
        failure_reason: row.get(5)?,
        created_at_ms: row.get(6)?,
        started_at_ms: row.get(7)?,
        finished_at_ms: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issue_board::model::now_ms;

    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn
    }

    #[test]
    fn numbers_increase_and_token_is_unique() {
        let conn = memory();
        assert_eq!(alloc_number(&conn).unwrap(), 1);
        assert_eq!(alloc_number(&conn).unwrap(), 2);
        let issue = Issue {
            id: "a".into(),
            number: 1,
            key: "T-1".into(),
            project_id: None,
            title: "One".into(),
            description: String::new(),
            status: "todo".into(),
            assignee_id: None,
            priority: "none".into(),
            category_id: "other".into(),
            created_at_ms: now_ms(),
            updated_at_ms: now_ms(),
        };
        insert_issue(&conn, &issue, "one", Some("tok")).unwrap();
        let again = Issue {
            id: "b".into(),
            number: 2,
            ..issue.clone()
        };
        assert!(insert_issue(&conn, &again, "two", Some("tok")).is_err());
        assert_eq!(get_issue(&conn, "T-1").unwrap().unwrap().id, "a");
    }

    #[test]
    fn legacy_issues_become_other_and_presets_are_seeded_once() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE issues (
               id TEXT PRIMARY KEY,
               number INTEGER NOT NULL UNIQUE,
               project_id TEXT,
               title TEXT NOT NULL,
               title_key TEXT NOT NULL,
               description TEXT NOT NULL DEFAULT '',
               status TEXT NOT NULL,
               assignee_id TEXT,
               priority TEXT NOT NULL DEFAULT 'none',
               client_token TEXT UNIQUE,
               created_at_ms INTEGER NOT NULL,
               updated_at_ms INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO issues(id, number, title, title_key, description, status, priority, created_at_ms, updated_at_ms)
             VALUES('old', 11, '分类', '分类', '', 'todo', 'medium', 1, 1)",
            [],
        )
        .unwrap();
        ensure_categories(&conn).unwrap();
        ensure_categories(&conn).unwrap();
        let issue = get_issue(&conn, "T-11").unwrap().unwrap();
        assert_eq!(issue.category_id, "other");
        let categories = list_categories(&conn).unwrap();
        assert_eq!(categories.len(), 5);
        assert!(categories
            .iter()
            .any(|category| category.id == "bugfix" && category.name.is_empty()));
        delete_category(&conn, "development").unwrap();
        ensure_categories(&conn).unwrap();
        assert!(get_category(&conn, "development").unwrap().is_none());
        assert!(get_category(&conn, "other").unwrap().is_some());
    }
}
