//! Shared values for browser automation. Event payloads stay free of page text,
//! form values, and screenshots; the UI localizes `summaryKey` and `errorCode`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const NOT_BOUND: &str = "NOT_BOUND";
pub const GRANT_EXPIRED: &str = "GRANT_EXPIRED";
pub const VIEW_BUSY: &str = "VIEW_BUSY";
pub const PAUSED: &str = "PAUSED";
pub const USER_TAKEOVER: &str = "USER_TAKEOVER";
pub const ORIGIN_DENIED: &str = "ORIGIN_DENIED";
pub const ACTION_DENIED: &str = "ACTION_DENIED";
pub const STALE_REF: &str = "STALE_REF";
pub const DOCUMENT_CHANGED: &str = "DOCUMENT_CHANGED";
pub const NOT_INTERACTABLE: &str = "NOT_INTERACTABLE";
pub const UNSUPPORTED: &str = "UNSUPPORTED";
pub const WAIT_TIMEOUT: &str = "WAIT_TIMEOUT";
pub const OUTCOME_UNKNOWN: &str = "OUTCOME_UNKNOWN";
pub const APPROVAL_EXPIRED: &str = "APPROVAL_EXPIRED";
pub const VIEW_GONE: &str = "VIEW_GONE";
pub const BRIDGE_UNAVAILABLE: &str = "BRIDGE_UNAVAILABLE";

#[derive(Debug, Clone)]
pub struct Fail {
    pub code: &'static str,
    pub retry: bool,
    pub safe_message: &'static str,
    pub next_step: &'static str,
}

pub fn fail(code: &'static str) -> Fail {
    let (retry, safe_message, next_step) = match code {
        NOT_BOUND | GRANT_EXPIRED => (
            false,
            "This chat is not allowed to read the page. Approve the open tab in the browser bar.",
            "grant",
        ),
        VIEW_BUSY => (
            false,
            "This page is busy or owned by another chat. Wait for the user.",
            "wait",
        ),
        PAUSED | USER_TAKEOVER => (
            false,
            "Automation is paused. Do not continue until the user resumes or approves again.",
            "wait",
        ),
        ORIGIN_DENIED | ACTION_DENIED => (
            false,
            "That action is outside the approved page. Do not switch tools to work around it.",
            "stop",
        ),
        STALE_REF | DOCUMENT_CHANGED => (
            true,
            "The page changed. Take one fresh snapshot and use only the new refs.",
            "snapshot",
        ),
        NOT_INTERACTABLE | UNSUPPORTED => (
            false,
            "The target is covered, disabled, or not a normal control. Ask the user to take over.",
            "manual",
        ),
        WAIT_TIMEOUT => (
            true,
            "The wait ended without the expected text. Read the latest snapshot before deciding.",
            "snapshot",
        ),
        OUTCOME_UNKNOWN => (
            false,
            "The write may already have happened. Check the page and do not repeat it.",
            "check",
        ),
        APPROVAL_EXPIRED => (
            false,
            "The click was not sent. Ask the user again if it is still needed.",
            "wait",
        ),
        VIEW_GONE | BRIDGE_UNAVAILABLE => (
            false,
            "The browser automation bridge is unavailable. Keep chatting; the user can browse manually.",
            "manual",
        ),
        _ => (false, "The browser action was rejected.", "stop"),
    };
    Fail {
        code,
        retry,
        safe_message,
        next_step,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowserSessionPurpose {
    #[default]
    Unspecified,
    LocalInteractive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Manual,
    ReadOnly,
    Interactive,
    Trusted,
    Paused,
    Confirming,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    pub enabled: bool,
    pub platform_ok: bool,
    pub node_ok: bool,
    pub reason_key: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationState {
    pub eligible_origin: Option<String>,
    pub can_remember_site: bool,
    pub enabled: bool,
    pub platform_ok: bool,
    pub mode: Mode,
    pub bound: bool,
    pub view_id: Option<String>,
    pub generation: u64,
    pub seq: u64,
    pub session_title: Option<String>,
    pub origin: Option<String>,
    pub expires_at_ms: Option<u64>,
    pub can_pause: bool,
    pub can_resume: bool,
    pub can_takeover: bool,
    pub can_grant_read: bool,
    pub can_grant_interact: bool,
    pub approval: Option<ApprovalView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachResult {
    pub ignored: bool,
    pub view_id: String,
    pub generation: u64,
    pub client_seq: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantResult {
    pub mode: Mode,
    pub view_id: String,
    pub generation: u64,
    pub origin: String,
    pub expires_at_ms: Option<u64>,
    pub session_title: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalView {
    pub approval_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enter_text: Option<String>,
    pub terminal: bool,
    pub view_id: String,
    pub generation: u64,
    pub origin: String,
    pub role: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationEvent {
    pub view_id: String,
    pub generation: u64,
    pub seq: u64,
    pub action_id: Option<String>,
    pub phase: String,
    pub summary_key: String,
    pub elapsed_ms: u64,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Outgoing {
    pub window_label: String,
    pub event: AutomationEvent,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionBody {
    pub action_id: String,
    pub status: &'static str,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub retry: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safe_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
}

impl ActionBody {
    pub fn ok(action_id: String, elapsed_ms: u64, data: Value) -> Self {
        Self {
            action_id,
            status: "ok",
            elapsed_ms,
            data: Some(data),
            code: None,
            retry: false,
            safe_message: None,
            next_step: None,
        }
    }

    pub fn err(action_id: String, elapsed_ms: u64, fail: &Fail) -> Self {
        Self {
            action_id,
            status: "error",
            elapsed_ms,
            data: None,
            code: Some(fail.code.to_string()),
            retry: fail.retry,
            safe_message: Some(fail.safe_message.to_string()),
            next_step: Some(fail.next_step.to_string()),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ActionRequest {
    pub v: u32,
    pub action_id: String,
    pub tool: String,
    #[serde(default)]
    pub args: Value,
}

pub fn tool_is_write(tool: &str) -> bool {
    matches!(
        tool,
        "browser_close_window" | "browser_press" | "browser_fill" | "browser_click" | "browser_select" | "browser_navigate" | "browser_scroll"
    )
}
