//! Fleet task files under the app data directory.
//!
//! `{dir}/{id}.json` is the dispatch record. `{dir}/{id}.steps.jsonl` is the
//! folded execution log. A torn last line is dropped on read.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::protocol::Step;
use super::schedule::TaskRecord;

pub fn tasks_dir() -> PathBuf {
    let dir = crate::paths::app_data_root().join("fleet").join("tasks");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn task_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

fn steps_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.steps.jsonl"))
}

pub fn save_task(dir: &Path, task: &TaskRecord) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(task).map_err(|e| e.to_string())?;
    crate::store_lock::write_bytes_atomic(&task_path(dir, &task.id), &bytes)
}

pub fn write_steps(dir: &Path, id: &str, steps: &[Step]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut body = String::new();
    for step in steps {
        body.push_str(&serde_json::to_string(step).map_err(|e| e.to_string())?);
        body.push('\n');
    }
    crate::store_lock::write_bytes_atomic(&steps_path(dir, id), body.as_bytes())
}

pub fn load_tasks(dir: &Path) -> Vec<TaskRecord> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !name.ends_with(".json") || name.ends_with(".steps.json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(task) = serde_json::from_str::<TaskRecord>(&text) {
            out.push(task);
        }
    }
    out.sort_by(|a, b| a.created_at_ms.cmp(&b.created_at_ms));
    out
}

pub fn load_steps(dir: &Path, id: &str) -> Vec<Step> {
    let Ok(text) = fs::read_to_string(steps_path(dir, id)) else {
        return Vec::new();
    };
    let mut lines: Vec<&str> = text.lines().collect();
    if let Some(last) = lines.last() {
        if serde_json::from_str::<Step>(last).is_err() {
            lines.pop();
        }
    }
    lines
        .into_iter()
        .filter_map(|line| serde_json::from_str::<Step>(line).ok())
        .collect()
}

pub fn delete_task_files(dir: &Path, id: &str) {
    let _ = fs::remove_file(task_path(dir, id));
    let _ = fs::remove_file(steps_path(dir, id));
}

/// Conversation records sit beside tasks: `{id}.json` plus `{id}.jsonl`.
/// They are not written into `settings.json` or `~/.atlas`.

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConversationRecord {
    pub id: String,
    pub agent_id: String,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub remote_session_id: String,
    #[serde(default)]
    pub session_stale: bool,
    /// Model last accepted by `session/set_model` on the live remote session.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub applied_model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    /// `idle`, `running`, or `offline`.
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptEntry {
    pub turn_id: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

pub fn conversations_dir() -> PathBuf {
    let dir = crate::paths::app_data_root()
        .join("fleet")
        .join("conversations");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn conversation_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

fn transcript_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.jsonl"))
}

fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn delete_conversation_files(dir: &Path, id: &str) {
    if !safe_id(id) {
        return;
    }
    let _ = fs::remove_file(conversation_path(dir, id));
    let _ = fs::remove_file(transcript_path(dir, id));
}

pub fn save_conversation(dir: &Path, conversation: &ConversationRecord) -> Result<(), String> {
    if !safe_id(&conversation.id) {
        return Err("invalid_id".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(conversation).map_err(|e| e.to_string())?;
    crate::store_lock::write_bytes_atomic(&conversation_path(dir, &conversation.id), &bytes)
}

pub fn load_conversations(dir: &Path) -> Vec<ConversationRecord> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !name.ends_with(".json") || name.ends_with(".jsonl") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(conversation) = serde_json::from_str::<ConversationRecord>(&text) {
            if safe_id(&conversation.id) {
                out.push(conversation);
            }
        }
    }
    out.sort_by(|a, b| a.updated_at_ms.cmp(&b.updated_at_ms));
    out
}

pub fn load_transcript(dir: &Path, id: &str) -> Vec<TranscriptEntry> {
    if !safe_id(id) {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(transcript_path(dir, id)) else {
        return Vec::new();
    };
    let mut lines: Vec<&str> = text.lines().collect();
    if let Some(last) = lines.last() {
        if serde_json::from_str::<TranscriptEntry>(last).is_err() {
            lines.pop();
        }
    }
    lines
        .into_iter()
        .filter_map(|line| serde_json::from_str::<TranscriptEntry>(line).ok())
        .collect()
}

/// Append transcript rows and keep at most 200 assistant steps.
pub fn append_transcript(dir: &Path, id: &str, extra: &[TranscriptEntry]) -> Result<(), String> {
    if !safe_id(id) {
        return Err("invalid_id".into());
    }
    let mut entries = load_transcript(dir, id);
    entries.extend(extra.iter().cloned());
    trim_assistant_steps(&mut entries, super::protocol::MAX_STEPS);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut body = String::new();
    for entry in &entries {
        body.push_str(&serde_json::to_string(entry).map_err(|e| e.to_string())?);
        body.push('\n');
    }
    crate::store_lock::write_bytes_atomic(&transcript_path(dir, id), body.as_bytes())
}

fn trim_assistant_steps(entries: &mut Vec<TranscriptEntry>, keep: usize) {
    let assistant: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.role == "assistant")
        .map(|(index, _)| index)
        .collect();
    if assistant.len() <= keep {
        return;
    }
    let drop_n = assistant.len() - keep;
    let drop: std::collections::HashSet<usize> = assistant.into_iter().take(drop_n).collect();
    let mut index = 0;
    entries.retain(|_| {
        let keep_row = !drop.contains(&index);
        index += 1;
        keep_row
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::schedule::new_task;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atlas-fleet-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn roundtrip_task_and_drop_torn_step_line() {
        let dir = scratch();
        let task = new_task("t1", "local", "/data/proj", "hello", 10);
        save_task(&dir, &task).unwrap();
        let loaded = load_tasks(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].prompt, "hello");

        let good = Step {
            kind: "message".into(),
            text: "ok".into(),
            tool_call_id: None,
            tool_name: None,
            title: None,
            status: None,
        };
        write_steps(&dir, "t1", &[good.clone()]).unwrap();
        let path = dir.join("t1.steps.jsonl");
        let mut raw = fs::read_to_string(&path).unwrap();
        raw.push_str("{\"kind\":\"thought\",\"text\":");
        fs::write(&path, raw).unwrap();
        let steps = load_steps(&dir, "t1");
        assert_eq!(steps, vec![good]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn conversation_transcript_drops_torn_line_and_caps_steps() {
        let dir = scratch();
        let conversation = ConversationRecord {
            id: "c1".into(),
            agent_id: "box".into(),
            cwd: "/data/proj".into(),
            model: String::new(),
            remote_session_id: String::new(),
            session_stale: false,
            applied_model: String::new(),
            title: String::new(),
            created_at_ms: 1,
            updated_at_ms: 1,
            status: "idle".into(),
        };
        save_conversation(&dir, &conversation).unwrap();
        assert_eq!(load_conversations(&dir).len(), 1);

        let user = TranscriptEntry {
            turn_id: "t".into(),
            role: "user".into(),
            text: "hello".into(),
            step: None,
            failure_reason: None,
        };
        let mut extra = vec![user.clone()];
        for i in 0..(crate::fleet::protocol::MAX_STEPS + 2) {
            extra.push(TranscriptEntry {
                turn_id: format!("s{i}"),
                role: "assistant".into(),
                text: String::new(),
                step: Some(Step {
                    kind: "message".into(),
                    text: format!("m{i}"),
                    tool_call_id: None,
                    tool_name: None,
                    title: None,
                    status: None,
                }),
                failure_reason: None,
            });
        }
        append_transcript(&dir, "c1", &extra).unwrap();
        let path = transcript_path(&dir, "c1");
        let mut raw = fs::read_to_string(&path).unwrap();
        raw.push_str("{\"turnId\":");
        fs::write(&path, raw).unwrap();
        let loaded = load_transcript(&dir, "c1");
        assert_eq!(
            loaded.first().map(|entry| entry.text.as_str()),
            Some("hello")
        );
        assert_eq!(
            loaded
                .iter()
                .filter(|entry| entry.role == "assistant")
                .count(),
            crate::fleet::protocol::MAX_STEPS
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
