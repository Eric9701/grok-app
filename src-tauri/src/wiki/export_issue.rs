//! Copy one accepted task into `raw/issues/` of the agent-default library.
//!
//! This does not compile. The person compiles the note when they want a wiki page.

use std::fs;
use std::path::Path;

use serde::Serialize;

use super::path::{require_project, user_path};
use super::project_key;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikiExportResult {
    pub path: String,
    pub library: String,
    pub skipped: bool,
    pub needs_overwrite: bool,
}

pub fn export_issue(issue_id: &str, overwrite: bool) -> Result<WikiExportResult, String> {
    if !crate::feature_mask::wiki_allowed() || !crate::feature_mask::issue_board_allowed() {
        return Err("forbidden".into());
    }
    let settings = crate::store::load_settings();
    let Some(library) = settings
        .wiki_libraries
        .iter()
        .find(|item| item.agent_default && !item.path.trim().is_empty())
    else {
        return Err("wiki_no_default".into());
    };
    let root = require_project(Path::new(&library.path))?;
    let detail = crate::issue_board::with_conn(|conn| {
        crate::issue_board::get_issue(conn, issue_id)
    })?;
    let projects = crate::issue_board::with_conn(crate::issue_board::list_projects)?;
    let categories = crate::issue_board::with_conn(crate::issue_board::list_categories)?;
    let project = detail
        .issue
        .project_id
        .as_deref()
        .and_then(|id| projects.iter().find(|item| item.id == id));
    let category = categories
        .iter()
        .find(|item| item.id == detail.issue.category_id)
        .map(crate::issue_board::category_prompt_label)
        .unwrap_or_else(|| detail.issue.category_id.clone());
    let identity = project
        .map(|item| project_key::identity_for(&item.cwd))
        .unwrap_or_else(|| project_key::ProjectIdentity { keys: Vec::new() });
    let body = render(
        &detail.issue.key,
        &detail.issue.title,
        &detail.issue.status,
        &category,
        project.map(|item| item.name.as_str()).unwrap_or(""),
        &project_key::format_block(&identity),
        &detail.issue.description,
        &detail
            .comments
            .iter()
            .filter(|comment| comment.actor != "system")
            .map(|comment| (comment.actor.as_str(), comment.body.as_str()))
            .collect::<Vec<_>>(),
    );
    let rel = format!("raw/issues/{}.md", safe_key(&detail.issue.key));
    let (skipped, needs_overwrite) = save_note(&root, &rel, &body, overwrite)?;
    Ok(WikiExportResult {
        path: rel,
        library: user_path(&root),
        skipped,
        needs_overwrite,
    })
}

pub(crate) fn render(
    key: &str,
    title: &str,
    status: &str,
    category: &str,
    project: &str,
    project_keys: &str,
    description: &str,
    comments: &[(&str, &str)],
) -> String {
    let mut out = format!("# {key} {title}\n\n");
    out.push_str(&format!("- key: {key}\n"));
    out.push_str(&format!("- status: {status}\n"));
    out.push_str(&format!("- category: {category}\n"));
    if !project.trim().is_empty() {
        out.push_str(&format!("- project: {project}\n"));
    }
    out.push('\n');
    out.push_str(project_keys);
    if !project_keys.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("\n## 说明\n\n");
    let description = description.trim();
    if description.is_empty() {
        out.push_str("(none)\n");
    } else {
        out.push_str(description);
        out.push('\n');
    }
    out.push_str("\n## 评论\n\n");
    if comments.is_empty() {
        out.push_str("(none)\n");
    } else {
        for (actor, body) in comments {
            out.push_str("### ");
            out.push_str(actor.trim());
            out.push_str("\n\n");
            out.push_str(body.trim());
            out.push_str("\n\n");
        }
    }
    out
}

pub(crate) fn save_note(
    root: &Path,
    rel: &str,
    body: &str,
    overwrite: bool,
) -> Result<(bool, bool), String> {
    let rel = super::path::normalize_rel(rel)?;
    if !rel.starts_with("raw/") || rel.contains("..") {
        return Err("wiki_path".into());
    }
    let dest = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if dest
        .symlink_metadata()
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("wiki_symlink".into());
    }
    if dest.is_file() {
        let current = fs::read_to_string(&dest).unwrap_or_default();
        if current == body {
            return Ok((true, false));
        }
        if !overwrite {
            return Ok((false, true));
        }
    }
    if let Some(parent) = dest.parent() {
        if parent
            .symlink_metadata()
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err("wiki_symlink".into());
        }
        fs::create_dir_all(parent).map_err(|err| format!("wiki_io:{err}"))?;
    }
    fs::write(&dest, body).map_err(|err| format!("wiki_io:{err}"))?;
    Ok((false, false))
}

fn safe_key(key: &str) -> String {
    let mut out = String::new();
    for ch in key.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        }
    }
    if out.is_empty() {
        "issue".into()
    } else {
        out.chars().take(80).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_skips_an_unchanged_file_and_asks_before_overwrite() {
        let dir = std::env::temp_dir().join(format!("atlas-wiki-export-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let body = render(
            "T-18",
            "知识库",
            "todo",
            "其他",
            "站点",
            "project-keys:\n- demo\n",
            "说明",
            &[("user", "记下结论")],
        );
        assert!(body.contains("T-18 知识库"));
        assert!(body.contains("记下结论"));
        assert!(!body.contains("system"));
        let (skipped, needs) = save_note(&dir, "raw/issues/T-18.md", &body, false).unwrap();
        assert!(!skipped && !needs);
        let (skipped, needs) = save_note(&dir, "raw/issues/T-18.md", &body, false).unwrap();
        assert!(skipped && !needs);
        let (skipped, needs) = save_note(&dir, "raw/issues/T-18.md", "changed\n", false).unwrap();
        assert!(!skipped && needs);
        assert_eq!(
            fs::read_to_string(dir.join("raw/issues/T-18.md")).unwrap(),
            body
        );
        let (skipped, needs) = save_note(&dir, "raw/issues/T-18.md", "changed\n", true).unwrap();
        assert!(!skipped && !needs);
        let _ = fs::remove_dir_all(&dir);
    }
}
