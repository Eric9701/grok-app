//! Per-chat writer for the live and background ACP pumps. Only the queue is
//! locked while submitting. Never hold its mutex during disk I/O or IPC.
use super::types::{tool_journal_richer, PendingCompletedToolJournal};
use super::{PendingSessionPersist, PendingStreamJournalFlush, SessionManager};
use crate::store::{self, ChatMessageStored};
use parking_lot::Mutex;
use std::{
    collections::{HashMap, VecDeque},
    sync::LazyLock,
    time::Instant,
};
use tokio::sync::oneshot;

enum Write {
    Stream(Box<ChatMessageStored>),
    Tool(PendingCompletedToolJournal),
    // A turn boundary must not coalesce with an intermediate snapshot.
    Finish(tauri::AppHandle, PendingSessionPersist),
    Barrier(oneshot::Sender<()>),
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<(Instant, Write)>,
    merged: usize,
}

impl Queue {
    fn push(&mut self, mut write: Write) {
        if let (Some((_, Write::Stream(prev))), Write::Stream(next)) =
            (self.pending.back_mut(), &mut write)
        {
            if prev.id == next.id {
                if next.created_at >= prev.created_at {
                    std::mem::swap(prev, next);
                }
                self.merged += 1;
                return;
            }
        }
        self.pending.push_back((Instant::now(), write));
    }
}

static QUEUES: LazyLock<Mutex<HashMap<String, Queue>>> = LazyLock::new(Default::default);

fn submit(id: String, write: Write) {
    let start = {
        let mut queues = QUEUES.lock();
        let start = !queues.contains_key(&id);
        queues.entry(id.clone()).or_default().push(write);
        start
    };
    if start {
        tauri::async_runtime::spawn_blocking(move || run(&id, persist_batch));
    }
}

pub(super) fn stream(flush: PendingStreamJournalFlush) {
    submit(flush.session_id, Write::Stream(Box::new(flush.message)));
}

pub(super) fn tool(job: PendingCompletedToolJournal) {
    submit(job.app_sid.clone(), Write::Tool(job));
}

/// Wait for all writes submitted *before* this point, never for later turns.
pub(super) async fn drain(id: &str) {
    let rx = {
        let mut queues = QUEUES.lock();
        let Some(queue) = queues.get_mut(id) else {
            return;
        };
        let (tx, rx) = oneshot::channel();
        queue.push(Write::Barrier(tx));
        rx
    };
    if rx.await.is_err() {
        tracing::error!(session = id, "journal writer dropped the flush barrier");
    }
}

pub(super) async fn finish(app: &tauri::AppHandle, pending: Vec<PendingSessionPersist>) {
    for item in pending {
        let id = match &item {
            PendingSessionPersist::StreamJournal(p) => &p.session_id,
            PendingSessionPersist::TurnBoundary(p) => &p.session_id,
        }
        .clone();
        submit(id.clone(), Write::Finish(app.clone(), item));
        drain(&id).await;
    }
}

// A panicking blocking task must never leave a dead queue in the map:
// pending barriers must release and the next submit must start a new worker.
struct WriterGuard<'a>(&'a str);

impl Drop for WriterGuard<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let pending = QUEUES.lock().remove(self.0);
            tracing::error!(
                session = self.0,
                remaining = pending.map_or(0, |q| q.pending.len()),
                "journal writer stopped unexpectedly"
            );
        }
    }
}

fn run(id: &str, mut persist: impl FnMut(&str, Vec<Write>) -> Result<(), String>) {
    let _guard = WriterGuard(id);
    loop {
        let (mut batch, merged) = {
            let mut queues = QUEUES.lock();
            let Some(q) = queues.get_mut(id) else { return };
            if q.pending.is_empty() {
                queues.remove(id);
                return;
            }
            (
                std::mem::take(&mut q.pending),
                std::mem::take(&mut q.merged),
            )
        };
        let depth = batch.len();
        let queued_ms = batch[0].0.elapsed().as_millis() as u64;
        let started = Instant::now();
        while let Some((_, write)) = batch.pop_front() {
            match write {
                Write::Barrier(tx) => {
                    let _ = tx.send(());
                }
                Write::Finish(app, item) => {
                    SessionManager::commit_session_persists(Some(&app), vec![item])
                }
                first => {
                    let mut jobs = vec![first];
                    while matches!(batch.front(), Some((_, Write::Stream(_) | Write::Tool(_)))) {
                        jobs.push(batch.pop_front().unwrap().1);
                    }
                    if let Err(error) = persist(id, jobs) {
                        tracing::error!(session = id, %error, "failed to persist ACP journal batch");
                    }
                }
            }
        }
        let write_ms = started.elapsed().as_millis() as u64;
        if queued_ms >= 250 || write_ms >= 250 || depth >= 32 {
            tracing::warn!(target: "session", session = id, depth, merged, queued_ms,
                write_ms, "slow ACP journal batch");
        }
    }
}

fn persist_batch(id: &str, jobs: Vec<Write>) -> Result<(), String> {
    let mut latest = None;
    store::update_messages(id, |messages| {
        let mut changes = 0;
        for job in jobs {
            if let Write::Stream(row) = &job {
                latest =
                    Some(latest.map_or(row.created_at, |prev| std::cmp::max(prev, row.created_at)));
            }
            if apply(messages, job) {
                changes += 1;
            }
        }
        changes
    })?;
    if let Some(at) = latest {
        // A queued snapshot can outlive an edit to the provider, title or
        // session binding. Only advance the activity timestamp.
        store::update_sessions_index(|rows| {
            if let Some(meta) = rows.iter_mut().find(|m| m.id == id) {
                meta.updated_at = meta.updated_at.max(at);
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn apply(messages: &mut Vec<ChatMessageStored>, job: Write) -> bool {
    match job {
        Write::Stream(row) => {
            if let Some(prev) = messages.iter_mut().find(|m| m.id == row.id) {
                if prev.created_at > row.created_at {
                    return false;
                }
                *prev = *row;
            } else {
                messages.push(*row);
            }
        }
        Write::Tool(job) => {
            debug_assert_eq!(
                job.mid.strip_prefix("tool-"),
                Some(job.tool_call_id.as_str())
            );
            if let Some(prev) = messages.iter_mut().find(|m| m.id == job.mid) {
                if !tool_journal_richer(&prev.content, &job.content) {
                    return false;
                }
                prev.content = job.content;
                prev.marker = Some("tool_step".into());
            } else {
                messages.push(ChatMessageStored {
                    id: job.mid,
                    role: "tool".into(),
                    content: job.content,
                    thought: None,
                    created_at: chrono::Utc::now(),
                    is_error: job.is_error,
                    attachments: None,
                    marker: Some("tool_step".into()),
                });
            }
        }
        _ => unreachable!(),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream_row(id: &str, revision: i64) -> Write {
        Write::Stream(Box::new(ChatMessageStored {
            id: id.into(),
            role: "assistant".into(),
            content: revision.to_string(),
            thought: None,
            created_at: chrono::DateTime::from_timestamp(revision, 0).unwrap(),
            is_error: false,
            attachments: None,
            marker: None,
        }))
    }

    #[test]
    fn merges_only_adjacent_cumulative_revisions() {
        let mut q = Queue::default();
        for n in 1..=1000 {
            q.push(stream_row("a", n));
        }
        q.push(stream_row("a", 2));
        q.push(Write::Tool(PendingCompletedToolJournal {
            app_sid: "sid".into(),
            mid: "tool-t".into(),
            tool_call_id: "t".into(),
            content: "tool_step|completed|read_file|test".into(),
            is_error: false,
        }));
        q.push(stream_row("a", 3));
        q.push(stream_row("b", 4));
        assert_eq!(q.merged, 1000);
        assert_eq!(q.pending.len(), 4);
        let mut rows = vec![];
        for (_, write) in q.pending {
            apply(&mut rows, write);
        }
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].content, "1000");
        assert_eq!(rows[1].id, "tool-t");
        assert_eq!(rows[2].id, "b");
    }

    #[tokio::test]
    async fn blocked_writer_allows_other_queues_to_run_and_preserves_barriers() {
        let slow = uuid::Uuid::new_v4().to_string();
        let fast = uuid::Uuid::new_v4().to_string();
        for id in [&slow, &fast] {
            let mut q = Queue::default();
            q.push(stream_row("a", 1));
            QUEUES.lock().insert(id.clone(), q);
        }
        let (started, ready) = oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let id = slow.clone();
        let worker = tokio::task::spawn_blocking(move || {
            let mut started = Some(started);
            let mut revisions = vec![];
            run(&id, |_, jobs| {
                if let Some(tx) = started.take() {
                    tx.send(()).unwrap();
                    blocked
                        .recv_timeout(std::time::Duration::from_secs(5))
                        .unwrap();
                }
                for item in jobs {
                    let Write::Stream(row) = item else {
                        panic!("unexpected job")
                    };
                    revisions.push(row.content);
                }
                Ok(())
            });
            revisions
        });
        ready.await.unwrap();
        for revision in 2..=1000 {
            submit(slow.clone(), stream_row("a", revision));
        }
        // A second worker can enter its storage callback while the first is
        // blocked. The store still coordinates actual file access separately.
        let mut processed = 0;
        run(&fast, |_, jobs| {
            processed += jobs.len();
            Ok(())
        });
        assert_eq!(processed, 1);
        drain(&fast).await;
        let (tx, mut rx) = oneshot::channel();
        submit(slow.clone(), Write::Barrier(tx));
        submit(slow.clone(), stream_row("a", 1001));
        assert!(matches!(
            rx.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        release.send(()).unwrap();
        rx.await.unwrap();
        drain(&slow).await;
        assert_eq!(worker.await.unwrap(), ["1", "1000", "1001"]);
        assert!(!QUEUES.lock().contains_key(&slow));
    }
}
