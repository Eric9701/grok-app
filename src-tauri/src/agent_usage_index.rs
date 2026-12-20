//! Best-effort history of committed desktop -> agent bindings.
//! A reconnected agent keeps its identity. The exporter counts each observed id once.
use super::{session_dir, SessionMeta};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, io::Read, path::Path};

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    truncated: bool,
    bindings: Vec<Binding>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Binding {
    agent_session_id: Option<String>,
    observed_ms: i64,
}

impl Index {
    fn record(&mut self, id: Option<&str>) {
        if self
            .bindings
            .last()
            .is_some_and(|b| b.agent_session_id.as_deref() == id)
        {
            return;
        }
        if self.bindings.len() >= 64 {
            self.bindings.remove(0);
            self.truncated = true;
        }
        self.bindings.push(Binding {
            agent_session_id: id.map(str::to_owned),
            observed_ms: chrono::Utc::now().timestamp_millis(),
        });
    }
}

fn read(path: &Path) -> std::io::Result<Index> {
    let index: Index =
        serde_json::from_reader(std::io::BufReader::new(fs::File::open(path)?.take(65536)))?;
    if index.bindings.len() > 64 {
        return Err(std::io::Error::other("oversized binding history"));
    }
    Ok(index)
}

pub(super) fn snapshot(rows: &[SessionMeta]) -> HashMap<String, Option<String>> {
    rows.iter()
        .map(|m| (m.id.clone(), m.agent_session_id.clone()))
        .collect()
}

// Called after successful index replacement under the existing transaction lock.
pub(super) fn committed(before: &HashMap<String, Option<String>>, rows: &[SessionMeta]) {
    for row in rows {
        let old = before.get(&row.id).and_then(Option::as_deref);
        let new = row.agent_session_id.as_deref();
        if old == new || Path::new(&row.id).file_name().and_then(|f| f.to_str()) != Some(&row.id) {
            continue;
        }
        let path = session_dir(&row.id).join("agent_generations.json");
        let mut index = match read(&path) {
            Ok(index) => index,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Index::default(),
            Err(_) => continue,
        };
        if old.is_some() {
            index.record(old);
        }
        index.record(new);
        if let Ok(bytes) = serde_json::to_vec(&index) {
            let _ = crate::store_lock::write_bytes_replace(&path, &bytes);
        }
    }
}

// Keep the last acknowledged configuration for exports after idle teardown.
// An unknown handshake replaces a previous snapshot, never inferred from prefs.
pub(crate) fn record_controls(
    app_id: &str,
    agent_id: &str,
    controls: Option<crate::acp_client::EffectiveTokenControls>,
) {
    if Path::new(app_id).file_name().and_then(|v| v.to_str()) != Some(app_id) {
        return;
    }
    let snapshot = serde_json::json!({"agentSessionId":agent_id, "observedMs":chrono::Utc::now().timestamp_millis(),
        "effective":controls});
    let path = session_dir(app_id).join("last_token_controls.json");
    let _ = crate::store_lock::write_bytes_replace(&path, snapshot.to_string().as_bytes());
}

pub(crate) fn last_controls(app_id: &str, current: Option<&str>) -> Option<serde_json::Value> {
    let current = current?;
    let file = fs::File::open(session_dir(app_id).join("last_token_controls.json")).ok()?;
    let value: serde_json::Value = serde_json::from_reader(file.take(4096)).ok()?;
    if value["agentSessionId"].as_str()? != current {
        return None;
    }
    let effective: Option<crate::acp_client::EffectiveTokenControls> =
        serde_json::from_value(value["effective"].clone()).ok()?;
    Some(
        serde_json::json!({"agentSessionId":current,"observedMs":value["observedMs"].as_i64(),
        "effective":effective}),
    )
}

pub(crate) fn export(id: &str, current: Option<&str>) -> serde_json::Value {
    let path = session_dir(id).join("agent_generations.json");
    let (mut index, source) = match read(&path) {
        Ok(index) => (index, "observed"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Index::default(), "not_produced"),
        Err(_) => (Index::default(), "read_failed"),
    };
    if current.is_some() || !index.bindings.is_empty() {
        index.record(current);
    }
    serde_json::json!({"schemaVersion":1,"appSessionId":id,"currentAgentId":current,
        "historySource":source, "history":index, "coverage":"partial"})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn agent_binding_reconnect_and_reset() {
        let mut index = Index::default();
        for id in [Some("a"), Some("a"), None, Some("b"), Some("a")] {
            index.record(id);
        }
        assert_eq!(index.bindings.len(), 4);
        assert!(index.bindings[1].agent_session_id.is_none());
        for n in 0..80 {
            index.record(Some(&n.to_string()));
        }
        assert!(index.truncated);
        assert_eq!(index.bindings.len(), 64);
    }
}
