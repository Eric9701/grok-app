//! Token controls for a local Atlas chat. Never rewrite the CLI's shared home.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TokenControls {
    pub suppress_turn_summary: bool,
    pub suppress_title_refresh: bool,
    pub auto_compact_percent: Option<u32>,
    pub mcp_output_bytes: Option<u32>,
}

impl Default for TokenControls {
    fn default() -> Self {
        // Applied only after capability negotiation for a dedicated local chat.
        // Explicit false is preserved for people who also use the CLI dashboard.
        Self {
            suppress_turn_summary: true,
            suppress_title_refresh: false,
            auto_compact_percent: None,
            mcp_output_bytes: None,
        }
    }
}

impl TokenControls {
    pub fn normalized(mut self) -> Self {
        self.auto_compact_percent = self.auto_compact_percent.filter(|v| (1..=100).contains(v));
        self.mcp_output_bytes = self.mcp_output_bytes.filter(|v| *v > 0);
        self
    }

    pub(super) fn apply_env(self, cmd: &mut Command) {
        let clean = self.normalized();
        if let Some(percent) = clean.auto_compact_percent {
            cmd.env("GROK_AUTO_COMPACT_THRESHOLD_PERCENT", percent.to_string());
        }
        if let Some(bytes) = clean.mcp_output_bytes {
            cmd.env("GROK_MAX_MCP_OUTPUT_BYTES", bytes.to_string());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LaunchControls {
    pub max_turns: Option<u32>,
    pub settings: TokenControls,
    pub dedicated: bool,
}

impl LaunchControls {
    pub(super) fn matches(&self, settings: &crate::store::AppSettings, turns: Option<u32>) -> bool {
        self.max_turns == super::resolve_max_agent_turns(turns, settings.max_agent_turns)
            && self.settings == settings.token_controls.normalized()
    }

    pub(super) fn attach(self, params: &mut Value) {
        // Do not overwrite director rules, replay flags or other ACP metadata.
        let mut policy = json!({ "version": 1 });
        if self.dedicated {
            policy["suppressTurnSummary"] = json!(self.settings.suppress_turn_summary);
            policy["suppressTitleRefresh"] = json!(self.settings.suppress_title_refresh);
        } else if let Some(n) = self.max_turns {
            // A shared leader never sees this client's process flags.
            policy["maxTurns"] = json!(n);
        } else {
            return;
        }
        params["_meta"]["atlasTokenControls"] = policy;
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveTokenControls {
    version: u32,
    max_turns: Option<u32>,
    turn_summary: bool,
    title_refresh: bool,
}

impl EffectiveTokenControls {
    pub(super) fn read(response: &Value) -> Option<Self> {
        let v = response.pointer("/_meta/atlasTokenControls")?;
        v.get("maxTurns")?;
        let flags: Self = serde_json::from_value(v.clone()).ok()?;
        (flags.version == 1 && flags.max_turns != Some(0)).then_some(flags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_controls_default_only_skips_the_dashboard_summary() {
        let old: TokenControls = serde_json::from_value(json!({})).unwrap();
        assert!(old.suppress_turn_summary);
        assert!(!old.suppress_title_refresh);
        let explicit: TokenControls = serde_json::from_value(json!({
            "suppressTurnSummary": false
        }))
        .unwrap();
        assert!(!explicit.suppress_turn_summary);
        assert!(!explicit.suppress_title_refresh);
    }

    #[test]
    fn token_controls_preserve_metadata_and_isolate_shared_clients() {
        let mut p = json!({"_meta":{"rules":"test","noReplay":true}});
        let mut launch = LaunchControls {
            dedicated: true,
            settings: TokenControls {
                suppress_turn_summary: true,
                ..Default::default()
            },
            max_turns: Some(2),
        };
        launch.attach(&mut p);
        assert_eq!(p["_meta"]["rules"], "test");
        assert_eq!(p["_meta"]["noReplay"], true);
        assert_eq!(
            p["_meta"]["atlasTokenControls"]["suppressTurnSummary"],
            true
        );
        assert_eq!(
            p["_meta"]["atlasTokenControls"]["suppressTitleRefresh"],
            false
        );
        launch.dedicated = false;
        let mut p = json!({});
        launch.attach(&mut p);
        assert_eq!(
            p["_meta"]["atlasTokenControls"],
            json!({"version":1,"maxTurns":2})
        );
    }

    #[test]
    fn token_controls_reject_stale_prewarm_and_unconfirmed_values() {
        let settings = crate::store::AppSettings::default();
        let launch = LaunchControls {
            dedicated: true,
            settings: TokenControls::default(),
            max_turns: None,
        };
        assert!(launch.matches(&settings, None));
        assert!(!launch.matches(&settings, Some(1)));
        assert!(EffectiveTokenControls::read(&json!({})).is_none());
        let mut result = json!({"_meta":{"atlasTokenControls":{
            "version":1, "maxTurns":2, "turnSummary":false, "titleRefresh":true
        }}});
        assert_eq!(
            EffectiveTokenControls::read(&result).unwrap().max_turns,
            Some(2)
        );
        result["_meta"]["atlasTokenControls"]["version"] = json!(2);
        assert!(EffectiveTokenControls::read(&result).is_none());
    }

    #[test]
    fn token_controls_only_override_explicit_valid_env_values() {
        let mut cmd = Command::new("atlas");
        TokenControls {
            auto_compact_percent: Some(101),
            mcp_output_bytes: Some(0),
            ..Default::default()
        }
        .apply_env(&mut cmd);
        assert_eq!(cmd.as_std().get_envs().count(), 0);
        TokenControls {
            auto_compact_percent: Some(60),
            mcp_output_bytes: Some(12000),
            ..Default::default()
        }
        .apply_env(&mut cmd);
        let vars: Vec<_> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| (k.to_str().unwrap(), v.unwrap().to_str().unwrap()))
            .collect();
        assert!(vars.contains(&("GROK_AUTO_COMPACT_THRESHOLD_PERCENT", "60")));
        assert!(vars.contains(&("GROK_MAX_MCP_OUTPUT_BYTES", "12000")));
        assert_eq!(vars.len(), 2);
    }
}
