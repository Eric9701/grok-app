//! Built-in WebView automation for one visible, approved page.
//!
//! The host owns the page and the grant. The Atlas session only receives a
//! short-lived loopback token for the tools, never the main session API token.

pub(crate) mod driver;
mod manager;
pub(crate) mod mcp;
pub(crate) mod policy;
pub(crate) mod popup;
pub(crate) mod routes;
pub(crate) mod types;

use std::sync::OnceLock;

pub use manager::platform_supported;
pub(crate) use manager::current_policy;
pub use types::BrowserSessionPurpose;
pub(crate) use mcp::{mcp_server_acp_entry, SERVER_NAME};

use manager::{Automation, Limits};
use types::Readiness;

fn global() -> &'static Automation {
    static GLOBAL: OnceLock<Automation> = OnceLock::new();
    GLOBAL.get_or_init(|| Automation::new(Limits::product()))
}

pub fn revoke_all() {
    global().revoke_all();
}

pub fn revoke_session(session_id: &str) {
    global().revoke_session(session_id);
}

/// Legacy Atlas and an explicit `atlas` runtime may receive the tools.
/// An unknown or foreign runtime is refused.
pub fn runtime_allows_browser(profile_id: Option<&str>) -> bool {
    let Some(id) = profile_id.map(str::trim).filter(|value| !value.is_empty()) else {
        return true;
    };
    match crate::agent_runtimes::profile_kind(id).as_deref() {
        Some("atlas") => true,
        Some(_) => false,
        None => false,
    }
}

pub fn readiness() -> Readiness {
    let enabled = crate::store::load_settings().browser_automation_enabled;
    let platform_ok = platform_supported();
    let node_ok = mcp::node_executable().is_some();
    let reason_key = if !platform_ok {
        "settings.browserAutomationUnavailable"
    } else if !node_ok {
        "settings.browserAutomationNodeMissing"
    } else if !enabled {
        "settings.browserAutomationOff"
    } else {
        "settings.browserAutomationReady"
    };
    Readiness {
        enabled,
        platform_ok,
        node_ok,
        reason_key,
    }
}

pub(crate) fn automation() -> &'static Automation {
    global()
}
