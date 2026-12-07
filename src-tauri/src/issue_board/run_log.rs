//! Folded execution log for one issue run.
//!
//! ACP `session/update` lines become thought, reply, and tool rows. Stderr and
//! a short status line are kept too. Raw frames are not stored. The file sits
//! next to the ledger, under `issue-board/logs/{id}.jsonl`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_STEPS: usize = 200;
const MAX_STEP_CHARS: usize = 4_000;
const MAX_STDERR: usize = 40;
const FLUSH_EVERY: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LogStep {
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

struct Live {
    steps: Vec<LogStep>,
    last_flush: Instant,
}

fn live_logs() -> &'static Mutex<HashMap<String, Live>> {
    static LOGS: LazyLock<Mutex<HashMap<String, Live>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    &LOGS
}

fn lock() -> std::sync::MutexGuard<'static, HashMap<String, Live>> {
    live_logs().lock().unwrap_or_else(|err| err.into_inner())
}

/// Run ids are uuid simple (32 hex digits). Anything else is ignored.
fn safe_id(raw: &str) -> Option<String> {
    let id = raw.trim();
    if id.len() == 32 && id.chars().all(|ch| ch.is_ascii_hexdigit()) {
        Some(id.to_ascii_lowercase())
    } else {
        None
    }
}

fn log_dir() -> PathBuf {
    crate::paths::app_data_root()
        .join("issue-board")
        .join("logs")
}

fn log_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.jsonl"))
}

pub fn read(run_id: &str) -> Vec<LogStep> {
    let Some(id) = safe_id(run_id) else {
        return Vec::new();
    };
    let guard = lock();
    if let Some(live) = guard.get(&id) {
        return live.steps.clone();
    }
    drop(guard);
    load_steps(&log_dir(), &id)
}

pub fn note(run_id: &str, kind: &str, text: &str) {
    let kind = match kind {
        "status" | "stderr" => kind,
        _ => return,
    };
    let text = clip(text.trim());
    if text.is_empty() {
        return;
    }
    edit(run_id, |steps| push_note(steps, kind, text));
}

pub fn observe_stdout(run_id: &str, line: &str) {
    edit(run_id, |steps| fold_line(steps, line));
}

pub fn observe_permission(run_id: &str, title: &str) {
    edit(run_id, |steps| push_permission(steps, title));
}

pub fn finish(run_id: &str) {
    let Some(id) = safe_id(run_id) else {
        return;
    };
    let mut guard = lock();
    let Some(live) = guard.remove(&id) else {
        return;
    };
    if !live.steps.is_empty() {
        let _ = write_steps(&log_dir(), &id, &live.steps);
    }
}

fn edit(run_id: &str, mutate: impl FnOnce(&mut Vec<LogStep>) -> bool) {
    let Some(id) = safe_id(run_id) else {
        return;
    };
    let dir = log_dir();
    let mut guard = lock();
    let fresh = !guard.contains_key(&id);
    let path = log_path(&dir, &id);
    let file_existed = fresh && path.is_file();
    let live = guard.entry(id.clone()).or_insert_with(|| Live {
        steps: if file_existed {
            load_steps(&dir, &id)
        } else {
            Vec::new()
        },
        last_flush: Instant::now()
            .checked_sub(FLUSH_EVERY + Duration::from_secs(1))
            .unwrap_or_else(Instant::now),
    });
    if !mutate(&mut live.steps) {
        if fresh && live.steps.is_empty() {
            guard.remove(&id);
        }
        return;
    }
    let due = file_existed || live.last_flush.elapsed() >= FLUSH_EVERY;
    if !due {
        return;
    }
    let steps = live.steps.clone();
    live.last_flush = Instant::now();
    let _ = write_steps(&dir, &id, &steps);
    if file_existed {
        guard.remove(&id);
    }
}

fn push_note(steps: &mut Vec<LogStep>, kind: &str, text: String) -> bool {
    if kind == "stderr" {
        let stderrs = steps.iter().filter(|step| step.kind == "stderr").count();
        if stderrs >= MAX_STDERR {
            if let Some(index) = steps.iter().position(|step| step.kind == "stderr") {
                steps.remove(index);
            }
        }
    }
    push_new(
        steps,
        LogStep {
            kind: kind.to_string(),
            text,
            title: None,
            status: None,
            tool_call_id: None,
        },
    )
}

fn push_permission(steps: &mut Vec<LogStep>, title: &str) -> bool {
    let title = clip(title.trim());
    push_new(
        steps,
        LogStep {
            kind: "tool".into(),
            text: String::new(),
            title: Some(if title.is_empty() {
                "permission".into()
            } else {
                title
            }),
            status: Some("allowed".into()),
            tool_call_id: None,
        },
    )
}

fn fold_line(steps: &mut Vec<LogStep>, line: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    if value.get("method").and_then(|method| method.as_str()) != Some("session/update") {
        return false;
    }
    let Some(update) = value.pointer("/params/update") else {
        return false;
    };
    let kind = update
        .get("sessionUpdate")
        .or_else(|| update.get("session_update"))
        .and_then(|item| item.as_str())
        .unwrap_or("");
    match kind {
        "agent_thought_chunk" => push_text(steps, "thought", &chunk_text(update)),
        "agent_message_chunk" => push_text(steps, "message", &chunk_text(update)),
        "tool_call" | "tool_call_update" => push_tool(steps, update),
        _ => false,
    }
}

fn push_text(steps: &mut Vec<LogStep>, kind: &str, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if let Some(last) = steps.last_mut() {
        if last.kind == kind && last.text.chars().count() < MAX_STEP_CHARS {
            let room = MAX_STEP_CHARS.saturating_sub(last.text.chars().count());
            let extra: String = text.chars().take(room).collect();
            if extra.is_empty() {
                return false;
            }
            last.text.push_str(&extra);
            return true;
        }
    }
    push_new(
        steps,
        LogStep {
            kind: kind.to_string(),
            text: clip(text),
            title: None,
            status: None,
            tool_call_id: None,
        },
    )
}

fn push_tool(steps: &mut Vec<LogStep>, update: &Value) -> bool {
    let id = update
        .get("toolCallId")
        .or_else(|| update.get("tool_call_id"))
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let name = update
        .get("title")
        .or_else(|| update.get("toolName"))
        .or_else(|| update.get("name"))
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(clip);
    let status = update
        .get("status")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.to_string());
    let text = clip(&chunk_text(update));
    if !id.is_empty() {
        if let Some(existing) = steps
            .iter_mut()
            .rev()
            .find(|step| step.tool_call_id.as_deref() == Some(id.as_str()))
        {
            let mut changed = false;
            if !text.is_empty() && existing.text != text {
                existing.text = text;
                changed = true;
            }
            if status.is_some() && existing.status != status {
                existing.status = status;
                changed = true;
            }
            if name.is_some() && existing.title != name {
                existing.title = name;
                changed = true;
            }
            return changed;
        }
    }
    if text.is_empty() && name.is_none() && status.is_none() {
        return false;
    }
    push_new(
        steps,
        LogStep {
            kind: "tool".into(),
            text,
            title: name,
            status,
            tool_call_id: if id.is_empty() { None } else { Some(id) },
        },
    )
}

fn push_new(steps: &mut Vec<LogStep>, step: LogStep) -> bool {
    if steps.len() >= MAX_STEPS {
        if let Some(index) = steps.iter().position(|item| item.kind == "stderr") {
            steps.remove(index);
        }
    }
    if steps.len() >= MAX_STEPS {
        return false;
    }
    steps.push(step);
    true
}

fn chunk_text(update: &Value) -> String {
    if let Some(text) = update.get("text").and_then(|value| value.as_str()) {
        return text.to_string();
    }
    if let Some(text) = update.get("content").and_then(|value| value.as_str()) {
        return text.to_string();
    }
    if let Some(text) = update
        .pointer("/content/text")
        .and_then(|value| value.as_str())
    {
        return text.to_string();
    }
    if let Some(items) = update.get("content").and_then(|value| value.as_array()) {
        let mut out = String::new();
        for item in items {
            if let Some(text) = item.get("text").and_then(|value| value.as_str()) {
                out.push_str(text);
            } else if let Some(text) = item.as_str() {
                out.push_str(text);
            }
        }
        return out;
    }
    // Tool results sometimes arrive as rawInput / rawOutput objects.
    if let Some(raw) = update.get("rawOutput").or_else(|| update.get("raw_output")) {
        if let Some(text) = raw.as_str() {
            return text.to_string();
        }
        if let Ok(text) = serde_json::to_string(raw) {
            if text != "null" && text != "{}" {
                return text;
            }
        }
    }
    String::new()
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_STEP_CHARS).collect()
}

fn load_steps(dir: &Path, id: &str) -> Vec<LogStep> {
    let Ok(text) = fs::read_to_string(log_path(dir, id)) else {
        return Vec::new();
    };
    let mut lines: Vec<&str> = text.lines().collect();
    if let Some(last) = lines.last() {
        if serde_json::from_str::<LogStep>(last).is_err() {
            lines.pop();
        }
    }
    lines
        .into_iter()
        .filter_map(|line| serde_json::from_str::<LogStep>(line).ok())
        .collect()
}

fn write_steps(dir: &Path, id: &str, steps: &[LogStep]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let mut body = String::new();
    for step in steps {
        body.push_str(&serde_json::to_string(step).map_err(|err| err.to_string())?);
        body.push('\n');
    }
    crate::store_lock::write_bytes_atomic(&log_path(dir, id), body.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thought(text: &str) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_thought_chunk","content":{{"type":"text","text":"{text}"}}}}}}}}"#
        )
    }

    #[test]
    fn thought_chunks_merge_and_tools_update_in_place() {
        let mut steps = Vec::new();
        assert!(fold_line(&mut steps, &thought("看一下")));
        assert!(fold_line(&mut steps, &thought("目录")));
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].kind, "thought");
        assert_eq!(steps[0].text, "看一下目录");
        assert!(fold_line(
            &mut steps,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Shell","status":"in_progress"}}}"#
        ));
        assert!(fold_line(
            &mut steps,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","rawOutput":"ok"}}}"#
        ));
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1].title.as_deref(), Some("Shell"));
        assert_eq!(steps[1].status.as_deref(), Some("completed"));
        assert_eq!(steps[1].text, "ok");
        assert!(!fold_line(&mut steps, "not json"));
        assert!(!fold_line(
            &mut steps,
            r#"{"method":"session/request_permission"}"#
        ));
    }

    #[test]
    fn message_is_kept_apart_from_thought() {
        let mut steps = Vec::new();
        assert!(fold_line(&mut steps, &thought("思考")));
        assert!(fold_line(
            &mut steps,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"审核通过"}}}}"#
        ));
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1].kind, "message");
        assert_eq!(steps[1].text, "审核通过");
    }

    #[test]
    fn permission_row_names_the_tool() {
        let mut steps = Vec::new();
        assert!(push_permission(&mut steps, "Shell"));
        assert_eq!(steps[0].kind, "tool");
        assert_eq!(steps[0].title.as_deref(), Some("Shell"));
        assert_eq!(steps[0].status.as_deref(), Some("allowed"));
        assert!(push_permission(&mut steps, "  "));
        assert_eq!(steps[1].title.as_deref(), Some("permission"));
    }

    #[test]
    fn torn_last_line_is_dropped() {
        let dir = std::env::temp_dir().join(format!("issue-log-{}", uuid::Uuid::new_v4().simple()));
        let id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let steps = vec![LogStep {
            kind: "message".into(),
            text: "保留".into(),
            title: None,
            status: None,
            tool_call_id: None,
        }];
        write_steps(&dir, id, &steps).unwrap();
        let path = log_path(&dir, id);
        let mut raw = fs::read_to_string(&path).unwrap();
        raw.push_str("{\"kind\":\"tool\"");
        fs::write(&path, raw).unwrap();
        let loaded = load_steps(&dir, id);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].text, "保留");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_rejects_a_path_like_id() {
        assert!(read("../secret").is_empty());
        assert!(read("").is_empty());
    }
}
