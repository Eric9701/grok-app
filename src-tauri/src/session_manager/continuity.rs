//! Per-chat stream durability and routing diagnostics. Keep failed snapshots
//! in memory only. The ordinary message journal remains the durable store.
use crate::store::{self, ChatMessageStored as Row};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, OnceLock},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Telemetry {
    last_agent_event_at: Option<i64>,
    last_routed_event_at: Option<i64>,
    last_stream_emit_at: Option<i64>,
    dropped_event_count: u64,
    dropped_event_reason: Option<&'static str>,
    last_journal_write_error: Option<String>,
    journal_dirty: bool,
    journal_bytes: u64,
}

#[derive(Default)]
struct Backlog {
    rows: Vec<Row>,
    disk_full: bool,
    generation: u64,
    deleted: bool,
}

#[derive(Default)]
struct Tracking {
    stats: Mutex<Telemetry>,
    writes: Mutex<Backlog>,
}

static CHATS: LazyLock<Mutex<HashMap<String, Arc<Tracking>>>> = LazyLock::new(Default::default);
static APP: OnceLock<AppHandle> = OnceLock::new();

pub(super) fn register(app: &AppHandle) {
    APP.get_or_init(|| app.clone());
}
fn tracking(id: &str) -> Arc<Tracking> {
    CHATS.lock().entry(id.to_owned()).or_default().clone()
}

pub(super) fn forget(id: &str) {
    let state = CHATS.lock().remove(id);
    if let Some(state) = state {
        state.writes.lock().deleted = true;
    }
}

pub(super) fn route(id: &str, drop_reason: Option<&'static str>) {
    let state = tracking(id);
    let mut stats = state.stats.lock();
    let at = chrono::Utc::now().timestamp_millis();
    stats.last_agent_event_at = Some(at);
    if let Some(reason) = drop_reason {
        stats.dropped_event_count += 1;
        stats.dropped_event_reason = Some(reason);
    } else {
        stats.last_routed_event_at = Some(at);
    }
}
pub(super) fn emitted(id: &str) {
    tracking(id).stats.lock().last_stream_emit_at = Some(chrono::Utc::now().timestamp_millis());
}

pub(super) fn diagnostic(id: &str) -> serde_json::Value {
    serde_json::to_value(&*tracking(id).stats.lock()).unwrap_or_default()
}

pub(crate) fn dirty(id: &str) -> bool {
    CHATS
        .lock()
        .get(id)
        .is_some_and(|state| state.stats.lock().journal_dirty)
}

pub(super) fn flush_interval(id: &str, normal: u64) -> u64 {
    let size = tracking(id).stats.lock().journal_bytes;
    if size >= 16 * 1024 * 1024 {
        normal.max(5000)
    } else if size >= 4 * 1024 * 1024 {
        normal.max(2000)
    } else {
        normal
    }
}

pub(crate) fn status(id: &str) -> serde_json::Value {
    let Some(state) = CHATS.lock().get(id).cloned() else {
        return serde_json::json!({"sessionId":id,"dirty":false,"diskFull":false});
    };
    let stats = state.stats.lock();
    serde_json::json!({"sessionId":id, "dirty":stats.journal_dirty,
        "diskFull":stats.journal_dirty && stats.last_journal_write_error.as_deref() == Some("disk_full")})
}

pub(crate) fn copy_text(id: &str) -> String {
    tracking(id)
        .writes
        .lock()
        .rows
        .iter()
        .filter(|r| r.role == "assistant" && r.marker.is_none() && !r.content.is_empty())
        .map(|r| r.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn merge(rows: &mut Vec<Row>, incoming: &Row) -> bool {
    if let Some(old) = rows.iter_mut().find(|r| r.id == incoming.id) {
        if incoming.role == "tool" {
            if !super::types::tool_journal_richer(&old.content, &incoming.content) {
                return false;
            }
            old.content.clone_from(&incoming.content);
            old.marker.clone_from(&incoming.marker);
        } else if incoming.created_at >= old.created_at {
            old.clone_from(incoming);
        } else {
            return false;
        }
    } else {
        rows.push(incoming.clone());
    }
    true
}

// Never wait on the disk writer on the event pump. Overlay only in UI reads.
pub(crate) fn overlay(id: &str, rows: &mut Vec<Row>) {
    if dirty(id) {
        for row in &tracking(id).writes.lock().rows {
            merge(rows, row);
        }
    }
}

fn write_rows(id: &str, rows: &[Row]) -> Result<(), String> {
    store::update_messages(id, |disk| {
        rows.iter().filter(|row| merge(disk, row)).count() as u32
    })?;
    // Never copy a stale binding, provider or preference back out of a
    // deferred stream snapshot. Only advance the session timestamp.
    if let Some(at) = rows
        .iter()
        .filter(|r| r.marker.as_deref() != Some("tool_step"))
        .map(|r| r.created_at)
        .max()
    {
        store::update_sessions_index(|index| {
            if let Some(meta) = index.iter_mut().find(|m| m.id == id) {
                meta.updated_at = meta.updated_at.max(at);
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn no_space(error: &str) -> bool {
    error.contains("os error 28)")
        || error.contains("os error 112)")
        || (error.contains("os error 39)") && cfg!(windows))
        || error.to_ascii_lowercase().contains("no space left")
}

impl Backlog {
    fn commit(
        &mut self,
        updates: Vec<Row>,
        force: bool,
        persist: impl FnOnce(&[Row]) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.deleted {
            return Ok(());
        }
        let waiting = !self.rows.is_empty();
        if waiting {
            for row in updates {
                merge(&mut self.rows, &row);
            }
        } else {
            self.rows = updates;
        }
        if self.rows.is_empty() || (waiting && !force) {
            return Ok(());
        }
        match persist(&self.rows) {
            Ok(()) => {
                self.rows.clear();
                self.disk_full = false;
                Ok(())
            }
            Err(error) => {
                self.disk_full = no_space(&error);
                if !waiting {
                    self.generation += 1;
                }
                Err(error)
            }
        }
    }
}

pub(super) fn persist(id: &str, rows: Vec<Row>, force: bool) -> Result<(), String> {
    commit(id, &tracking(id), rows, force, None)
}

fn commit(
    id: &str,
    state: &Arc<Tracking>,
    rows: Vec<Row>,
    force: bool,
    retry: Option<u64>,
) -> Result<(), String> {
    let mut queue = state.writes.lock();
    let was_dirty = !queue.rows.is_empty();
    if queue.deleted || retry.is_some_and(|g| g != queue.generation || !was_dirty) {
        return Ok(());
    }
    let result = queue.commit(rows, force, |batch| write_rows(id, batch));
    let pending = !queue.rows.is_empty();
    let generation = queue.generation;
    let size = if result.is_ok() && !pending {
        std::fs::metadata(crate::paths::session_dir(id).join("messages.json"))
            .ok()
            .map(|m| m.len())
    } else {
        None
    };
    {
        let mut stats = state.stats.lock();
        if let Some(bytes) = size {
            stats.journal_bytes = bytes;
        }
        stats.journal_dirty = pending;
        if result.is_err() {
            stats.last_journal_write_error = Some(
                if queue.disk_full {
                    "disk_full"
                } else {
                    "write_failed"
                }
                .into(),
            );
        }
    }
    drop(queue);
    if was_dirty != pending || result.is_err() && retry.is_none() {
        if let Some(app) = APP.get() {
            let _ = app.emit("session://journal_status", status(id));
            if !pending {
                let _ = app.emit(
                    "session://journal_reconciled",
                    serde_json::json!({"sessionId":id,"changed":1}),
                );
            }
        }
    }
    if !was_dirty && pending {
        let id = id.to_owned();
        let state = Arc::clone(state);
        tauri::async_runtime::spawn(async move {
            for delay in [1, 4, 12] {
                tokio::time::sleep(Duration::from_secs(delay)).await;
                let state = state.clone();
                let sid = id.clone();
                let saved = tauri::async_runtime::spawn_blocking(move || {
                    commit(&sid, &state, vec![], true, Some(generation))
                })
                .await;
                if matches!(saved, Ok(Ok(()))) {
                    if let Some(app) = APP.get() {
                        if let Some(mgr) = app.try_state::<Arc<super::SessionManager>>() {
                            mgr.flush_pending_soft_respawn(app, &id).await;
                        }
                    }
                    break;
                }
            }
        });
    }
    result
}

pub(crate) async fn retry(id: &str) -> Result<(), String> {
    super::journal_writer::drain(id).await;
    let id = id.to_owned();
    let state = tracking(&id);
    tauri::async_runtime::spawn_blocking(move || commit(&id, &state, vec![], true, None))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(revision: i64) -> Row {
        Row {
            id: "reply".into(),
            role: "assistant".into(),
            content: revision.to_string(),
            thought: Some("private".into()),
            created_at: chrono::DateTime::from_timestamp(revision, 0).unwrap(),
            marker: None,
            attachments: None,
            is_error: false,
        }
    }

    #[test]
    fn r09_enospc_keeps_latest_reply_and_reports_dirty() {
        let mut q = Backlog::default();
        assert!(q
            .commit(vec![row(1)], true, |_| Err(
                "write temp: No space left on device (os error 28)".into()
            ))
            .is_err());
        assert!(q.disk_full);
        assert!(no_space("write temp: disk (os error 112)"));
        assert!(!no_space("permission denied"));
        q.commit(vec![row(2)], false, |_| {
            panic!("no repeated I/O during backoff")
        })
        .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let chat = tracking(&id);
        *chat.writes.lock() = q;
        chat.stats.lock().journal_dirty = true;
        chat.stats.lock().last_journal_write_error = Some("disk_full".into());
        let mut rows = vec![row(1)];
        overlay(&id, &mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].content, "2");
        assert_eq!(copy_text(&id), "2");
        assert_eq!(status(&id)["diskFull"], true);
        forget(&id);
    }

    #[test]
    fn r10_retry_is_idempotent_and_rejects_stale_snapshots() {
        let mut q = Backlog::default();
        let mut disk = vec![row(1)];
        q.commit(vec![row(4)], true, |_| Err("disk full".into()))
            .unwrap_err();
        q.commit(vec![row(3)], true, |_| Err("disk full".into()))
            .unwrap_err();
        q.commit(vec![], true, |batch| {
            for r in batch {
                merge(&mut disk, r);
            }
            Ok(())
        })
        .unwrap();
        assert!(q.rows.is_empty());
        assert_eq!(disk.len(), 1);
        assert_eq!(disk[0].content, "4");
        q.commit(vec![], true, |_| {
            panic!("retry must not duplicate a successful write")
        })
        .unwrap();
    }

    #[test]
    fn routing_telemetry_and_large_journal_intervals_are_isolated() {
        let id = uuid::Uuid::new_v4().to_string();
        route(&id, None);
        route(&id, Some("no_matching_agent"));
        emitted(&id);
        let d = diagnostic(&id);
        assert_eq!(d["droppedEventCount"], 1);
        assert!(d["lastStreamEmitAt"].is_number() && d["lastRoutedEventAt"].is_number());
        tracking(&id).stats.lock().journal_bytes = 23_000_000;
        assert_eq!(flush_interval(&id, 300), 5000);
        assert_eq!(flush_interval(&id, 15000), 15000);
        forget(&id);
    }
}
