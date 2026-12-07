//! Issue-board records. The sidebar project list and runtime profiles stay outside.

use serde::{Deserialize, Serialize};

pub const HUMAN_ID: &str = "human";

pub const STATUSES: &[&str] = &[
    "backlog",
    "todo",
    "in_progress",
    "in_review",
    "blocked",
    "done",
    "cancelled",
];

pub const PRIORITIES: &[&str] = &["none", "low", "medium", "high", "urgent"];

pub const OTHER_CATEGORY_ID: &str = "other";

/// Stable ids. Display names stay empty until a person renames them.
pub const BUILTIN_CATEGORIES: &[(&str, i64, &str)] = &[
    ("requirement", 0, "blue"),
    ("design", 1, "violet"),
    ("development", 2, "green"),
    ("bugfix", 3, "rose"),
    ("other", 4, "gray"),
];

pub const CATEGORY_SWATCHES: &[&str] = &[
    "slate", "blue", "green", "amber", "gray", "violet", "rose", "teal",
];

pub fn closed_status(status: &str) -> bool {
    matches!(status, "done" | "cancelled")
}

pub fn valid_status(status: &str) -> bool {
    STATUSES.contains(&status)
}

pub fn valid_priority(priority: &str) -> bool {
    PRIORITIES.contains(&priority)
}

pub fn valid_swatch(swatch: &str) -> bool {
    CATEGORY_SWATCHES.contains(&swatch)
}

pub fn builtin_category_label(id: &str) -> Option<&'static str> {
    match id {
        "requirement" => Some("需求"),
        "design" => Some("设计"),
        "development" => Some("开发"),
        "bugfix" => Some("改 bug"),
        "other" => Some("其他"),
        _ => None,
    }
}

pub fn category_prompt_label(category: &Category) -> String {
    let custom = category.name.trim();
    if !custom.is_empty() {
        return custom.to_string();
    }
    builtin_category_label(&category.id)
        .unwrap_or(category.id.as_str())
        .to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub description: String,
    pub cwd: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub instructions: String,
    pub runtime_profile_id: String,
    /// Empty means the runtime profile's own model.
    pub model: String,
    pub max_concurrent: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    /// Empty means the built-in label. A stored name is shown in every language.
    pub name: String,
    pub sort_order: i64,
    pub swatch: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub id: String,
    pub number: i64,
    pub key: String,
    pub project_id: Option<String>,
    pub title: String,
    pub description: String,
    pub status: String,
    pub assignee_id: Option<String>,
    pub priority: String,
    pub category_id: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    pub issue_id: String,
    pub actor: String,
    pub body: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub issue_id: String,
    pub agent_id: String,
    pub status: String,
    pub error: Option<String>,
    pub failure_reason: Option<String>,
    pub created_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub finished_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IssueSummary {
    #[serde(flatten)]
    pub issue: Issue,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_run: Option<Run>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IssueDetail {
    #[serde(flatten)]
    pub issue: Issue,
    pub comments: Vec<Comment>,
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IssueWrite {
    pub issue: IssueDetail,
    pub reused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

/// A run just reached a terminal state. The host shows this to the user.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunNotice {
    pub issue_id: String,
    pub key: String,
    pub title: String,
    pub outcome: String,
    pub reason: String,
}

/// One claimed execution. The runner hands this to a `TaskExecutor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpec {
    pub run_id: String,
    pub issue_id: String,
    pub agent_id: String,
    pub profile_id: String,
    /// Empty means the runtime profile's own model.
    pub model: String,
    pub cwd: String,
    pub prompt: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub cwd: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPatch {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub runtime_profile_id: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub max_concurrent: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueInput {
    #[serde(default)]
    pub project_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub assignee_id: Option<String>,
    #[serde(default)]
    pub start: Option<bool>,
    #[serde(default)]
    pub client_token: Option<String>,
    #[serde(default)]
    pub allow_duplicate: bool,
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentInput {
    pub issue_id: String,
    pub body: String,
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignInput {
    pub issue_id: String,
    #[serde(default)]
    pub assignee_id: Option<String>,
    #[serde(default)]
    pub start: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusInput {
    pub issue_id: String,
    pub status: String,
    #[serde(default)]
    pub start: Option<bool>,
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLinkInput {
    #[serde(default)]
    pub issue_id: String,
    /// Empty or missing clears the project.
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueQuery {
    #[serde(default)]
    pub project_id: Option<String>,
    /// When true, only issues with no project. Ignores `project_id`.
    #[serde(default)]
    pub unscoped: bool,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub assignee_id: Option<String>,
    #[serde(default)]
    pub category_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryInput {
    pub name: String,
    #[serde(default)]
    pub swatch: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryPatch {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub sort_order: Option<i64>,
    #[serde(default)]
    pub swatch: Option<String>,
    /// `up` or `down`. Swaps order with the neighbor and does not start a run.
    #[serde(default)]
    pub direction: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryLinkInput {
    #[serde(default)]
    pub issue_id: String,
    pub category_id: String,
}

pub fn issue_key(number: i64) -> String {
    format!("T-{number}")
}

pub fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
