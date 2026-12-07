//! When a change may queue a run. Pure: no database and no process.

use super::model::{closed_status, HUMAN_ID};

pub fn title_key(title: &str) -> String {
    title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn clamp_concurrent(value: i64) -> i64 {
    value.clamp(1, 8)
}

/// An agent assignee outside `backlog` / terminal statuses queues one run.
/// `start: false`, a human assignee, and an already-active run do not.
pub fn should_enqueue(
    status: &str,
    assignee_id: Option<&str>,
    start: bool,
    has_active_run: bool,
) -> bool {
    if !start || has_active_run || status == "backlog" || closed_status(status) {
        return false;
    }
    match assignee_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) if id != HUMAN_ID => true,
        _ => false,
    }
}

/// A finished process does not change the issue. Failure moves it to `blocked`
/// unless the issue is already terminal. Cancel leaves a non-progress status
/// alone and returns an in-progress issue to `todo`.
pub fn issue_status_after_run(current: &str, end: RunEndKind) -> Option<&'static str> {
    match end {
        RunEndKind::Completed => None,
        RunEndKind::Failed if !closed_status(current) => Some("blocked"),
        RunEndKind::Failed => None,
        RunEndKind::Cancelled if current == "in_progress" => Some("todo"),
        RunEndKind::Cancelled => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEndKind {
    Completed,
    Failed,
    Cancelled,
}

pub fn active_run(status: &str) -> bool {
    matches!(status, "queued" | "claimed" | "running")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_key_folds_case_and_space() {
        assert_eq!(title_key("  Fix   Login "), title_key("fix login"));
    }

    #[test]
    fn enqueue_rules() {
        assert!(!should_enqueue("backlog", Some("a"), true, false));
        assert!(!should_enqueue("todo", Some(HUMAN_ID), true, false));
        assert!(!should_enqueue("todo", None, true, false));
        assert!(!should_enqueue("done", Some("a"), true, false));
        assert!(!should_enqueue("cancelled", Some("a"), true, false));
        assert!(!should_enqueue("todo", Some("a"), false, false));
        assert!(!should_enqueue("todo", Some("a"), true, true));
        assert!(should_enqueue("todo", Some("a"), true, false));
        assert!(should_enqueue("in_review", Some("a"), true, false));
        assert!(should_enqueue("blocked", Some("a"), true, false));
    }

    #[test]
    fn run_end_does_not_complete_the_issue() {
        assert_eq!(
            issue_status_after_run("in_progress", RunEndKind::Completed),
            None
        );
        assert_eq!(
            issue_status_after_run("in_review", RunEndKind::Completed),
            None
        );
        assert_eq!(
            issue_status_after_run("in_progress", RunEndKind::Failed),
            Some("blocked")
        );
        assert_eq!(issue_status_after_run("done", RunEndKind::Failed), None);
        assert_eq!(
            issue_status_after_run("in_progress", RunEndKind::Cancelled),
            Some("todo")
        );
        assert_eq!(
            issue_status_after_run("in_review", RunEndKind::Cancelled),
            None
        );
    }
}
