//! Bind only open parent tools to their own children. A live heartbeat
//! preserves ownership, but elapsed time alone never resets the stall clock.
use super::{LiveSession, SessionManager};
use crate::acp_client::{SubagentPhase, SubagentUpdate};
use serde_json::Value;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Default, Debug)]
pub(super) struct ChildWaits {
    tools: HashMap<String, Wait>,
}

#[derive(Default, Debug)]
struct Wait {
    spawn: Option<String>,
    children: HashMap<String, Counters>,
    last_frame: Option<Instant>,
}

#[derive(Default, Debug)]
struct Counters {
    tools: u64,
    turns: u64,
    tokens: u64,
    errors: u64,
    elapsed: u64,
    finished: bool,
}

impl Counters {
    fn observe(&mut self, sub: &SubagentUpdate) -> Option<bool> {
        if self.finished || sub.duration_ms.is_some_and(|ms| ms < self.elapsed) {
            return None;
        }
        self.elapsed = sub.duration_ms.unwrap_or(self.elapsed);
        self.finished = sub.phase == SubagentPhase::Finished;
        let mut changed = self.finished;
        for (slot, value) in [
            (&mut self.tools, sub.tool_call_count),
            (&mut self.turns, sub.turn_count),
            (&mut self.tokens, sub.tokens_used),
            (&mut self.errors, sub.error_count),
        ] {
            if let Some(n) = value.filter(|n| *n > *slot) {
                *slot = n;
                changed = true;
            }
        }
        Some(changed)
    }
}

impl ChildWaits {
    pub(super) fn clear(&mut self) {
        self.tools.clear();
    }
    pub(super) fn remove(&mut self, id: &str) {
        self.tools.remove(id);
    }
    pub(super) fn last_frame(&self, id: &str) -> Option<Instant> {
        self.tools.get(id)?.last_frame
    }

    pub(super) fn register(&mut self, id: &str, raw: &Value) {
        if self.tools.contains_key(id) {
            return;
        }
        let Some(input) = raw.get("rawInput").or_else(|| raw.get("raw_input")) else {
            return;
        };
        let name = raw
            .pointer("/_meta/x.ai~1tool/name")
            .and_then(Value::as_str)
            .or_else(|| raw.get("title").and_then(Value::as_str));
        let mut wait = Wait::default();
        match name {
            Some("spawn_subagent" | "Task") => {
                if input["background"] == true || input["run_in_background"] == true {
                    return;
                }
                let Some(desc) = input["description"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return;
                };
                wait.spawn = Some(desc.to_owned());
            }
            Some("get_command_or_subagent_output" | "get_task_output" | "wait_tasks") => {
                if name != Some("wait_tasks") && input["timeout_ms"].as_u64().unwrap_or(0) == 0 {
                    return;
                }
                for target in input["task_ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(std::iter::once(&input["task_id"]))
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    wait.children
                        .insert(target.to_string(), Counters::default());
                }
                if wait.children.is_empty() {
                    return;
                }
            }
            _ => return,
        }
        self.tools.insert(id.to_owned(), wait);
    }

    fn bind_spawn(&mut self, sub: &SubagentUpdate) {
        let Some(desc) = sub.description.as_deref() else {
            return;
        };
        let mut matching = self
            .tools
            .values_mut()
            .filter(|w| w.spawn.as_deref() == Some(desc));
        let Some(wait) = matching.next() else {
            return;
        };
        // Parallel spawns with the same description are ambiguous.
        if matching.next().is_none() {
            wait.spawn = None;
            wait.children
                .insert(sub.subagent_id.clone(), Counters::default());
        }
    }
}

impl SessionManager {
    pub(super) fn child_payload(
        s: &mut LiveSession,
        process_id: &str,
        agent_id: Option<&str>,
        sub: &SubagentUpdate,
    ) -> Option<Value> {
        if s.process_id != process_id
            || [agent_id, sub.parent_session_id.as_deref()]
                .into_iter()
                .flatten()
                .any(|id| Some(id) != s.meta.agent_session_id.as_deref())
        {
            return None;
        }
        // A background child may finish between prompts. Preserve its Tasks
        // panel lifecycle, but never let idle/replayed events touch a turn.
        if Self::is_session_load_replay(s) {
            return Some(sub.to_payload(&s.app_session_id));
        }
        if sub.phase == SubagentPhase::Spawned {
            s.child_waits.bind_spawn(sub);
        }
        let mut matching = Vec::new();
        let mut progress = false;
        let now = Instant::now();
        for (id, wait) in &mut s.child_waits.tools {
            if !s.open_tool_ids.contains(id) {
                continue;
            }
            let Some(counter) = wait.children.get_mut(&sub.subagent_id) else {
                continue;
            };
            let Some(changed) = counter.observe(sub) else {
                continue;
            };
            wait.last_frame = Some(now);
            if changed {
                s.open_tool_seen_at.insert(id.clone(), now);
                progress = true;
            }
            matching.push(id.clone());
        }
        if progress {
            Self::touch_stream_progress_locked(s);
        }
        let mut payload = sub.to_payload(&s.app_session_id);
        payload["waitingToolIds"] = serde_json::json!(matching);
        Some(payload)
    }
}
