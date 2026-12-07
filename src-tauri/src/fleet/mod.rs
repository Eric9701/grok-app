//! Atlas Fleet leader.
//!
//! Queues tasks, watches remote workers that dial `/ws`, and runs local tasks
//! with `atlas agent stdio`. Desktop sessions, Relay, and `agent serve` stay
//! on their own paths.

mod local_agent;
mod protocol;
mod schedule;
mod store;
mod ws_server;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::ws::WebSocket;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot, Notify};

use protocol::{
    dispatch_agent_id, initialize_line, models_from_acp_result, normalize_model_id, parse_incoming,
    permission_result_line, preview_text, remote_cwd_ok, session_cancel_line,
    session_id_from_result, session_new_line, session_prompt_line, session_set_model_line,
    validate_listen, worker_command, InFrame, LineEvent, Step, DEFAULT_BIND, LOCAL_AGENT,
};
use schedule::{is_chat, is_terminal, take_terminal_chats, TaskRecord, GRACE_MS, MAX_TERMINAL};
use store::{ConversationRecord, TranscriptEntry};

const MAX_WORKERS: usize = 32;
static RPC: AtomicU64 = AtomicU64::new(1);
static STARTED: AtomicBool = AtomicBool::new(false);

struct WorkerSlot {
    gen: u64,
    stop: Arc<AtomicBool>,
}

struct WorkerModels {
    models: Vec<protocol::ListedModel>,
    current_model_id: String,
}

struct Hub {
    dir: PathBuf,
    conv_dir: PathBuf,
    tasks: Vec<TaskRecord>,
    conversations: Vec<ConversationRecord>,
    steps: HashMap<String, Vec<Step>>,
    dirty: HashSet<String>,
    cancel: HashMap<String, Arc<AtomicBool>>,
    kick: Arc<Notify>,
    workers: HashMap<String, WorkerSlot>,
    last_address: HashMap<String, String>,
    models_by_agent: HashMap<String, WorkerModels>,
    next_gen: u64,
    enabled: bool,
    saved_bind: String,
    token: String,
    listening: bool,
    listen_error: Option<String>,
    listen_shutdown: Option<oneshot::Sender<()>>,
    local_running: bool,
}

impl Hub {
    fn new() -> Self {
        Self {
            dir: store::tasks_dir(),
            conv_dir: store::conversations_dir(),
            tasks: Vec::new(),
            conversations: Vec::new(),
            steps: HashMap::new(),
            dirty: HashSet::new(),
            cancel: HashMap::new(),
            kick: Arc::new(Notify::new()),
            workers: HashMap::new(),
            last_address: HashMap::new(),
            models_by_agent: HashMap::new(),
            next_gen: 0,
            enabled: false,
            saved_bind: DEFAULT_BIND.into(),
            token: String::new(),
            listening: false,
            listen_error: None,
            listen_shutdown: None,
            local_running: false,
        }
    }
}

fn hub() -> &'static Mutex<Hub> {
    static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();
    HUB.get_or_init(|| Mutex::new(Hub::new()))
}

fn with_hub<T>(f: impl FnOnce(&mut Hub) -> T) -> T {
    let mut guard = hub().lock().unwrap_or_else(|err| err.into_inner());
    f(&mut guard)
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn next_rpc() -> u64 {
    RPC.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn hub_token() -> String {
    with_hub(|h| h.token.clone())
}

pub(crate) fn can_take_worker(agent_id: &str) -> bool {
    with_hub(|h| h.workers.contains_key(agent_id) || h.workers.len() < MAX_WORKERS)
}

fn token_last4(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() < 8 {
        return String::new();
    }
    chars[chars.len() - 4..].iter().collect()
}

fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

#[derive(Debug)]
enum DriveEnd {
    Completed { session_id: String },
    Failed { reason: String, message: String },
    Cancelled,
    Disconnected,
}

enum Seen {
    Result(Value),
    Error(String),
    Cancelled,
    Disconnected,
    TimedOut,
}

async fn next_matching(
    out: &mpsc::UnboundedSender<String>,
    lines: &mut mpsc::UnboundedReceiver<LineEvent>,
    cancel: &AtomicBool,
    stop: &AtomicBool,
    want: u64,
    deadline: Option<Instant>,
    on_step: &mut impl FnMut(Step),
) -> Seen {
    loop {
        if stop.load(Ordering::Relaxed) {
            return Seen::Disconnected;
        }
        if cancel.load(Ordering::Relaxed) {
            return Seen::Cancelled;
        }
        let slice = match deadline {
            Some(deadline) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Seen::TimedOut;
                }
                left.min(Duration::from_millis(200))
            }
            None => Duration::from_millis(200),
        };
        tokio::select! {
            _ = tokio::time::sleep(slice) => {}
            ev = lines.recv() => {
                match ev {
                    Some(LineEvent::Line(line)) => match parse_incoming(&line) {
                        InFrame::Result { id, result } if id == want => return Seen::Result(result),
                        InFrame::Error { id, message } if id == want => return Seen::Error(message),
                        InFrame::Update(step) => on_step(step),
                        InFrame::Permission { id, option_id } => {
                            let _ = out.send(permission_result_line(id, &option_id));
                        }
                        InFrame::Initialize { id } => {
                            let _ = out.send(protocol::initialize_result_line(id));
                        }
                        _ => {}
                    },
                    Some(LineEvent::Closed) | None => return Seen::Disconnected,
                }
            }
        }
    }
}

fn env_failed(message: impl Into<String>) -> DriveEnd {
    DriveEnd::Failed {
        reason: "environment_prepare_failed".into(),
        message: message.into(),
    }
}

async fn drive(
    task: &TaskRecord,
    out: &mpsc::UnboundedSender<String>,
    lines: &mut mpsc::UnboundedReceiver<LineEvent>,
    cancel: &AtomicBool,
    stop: &AtomicBool,
    initialize: bool,
    resume_session: &str,
    set_model: bool,
    on_step: &mut impl FnMut(Step),
    on_session: &mut impl FnMut(&str, &str),
) -> DriveEnd {
    if initialize {
        let id = next_rpc();
        if out.send(initialize_line(id)).is_err() {
            return DriveEnd::Disconnected;
        }
        match next_matching(
            out,
            lines,
            cancel,
            stop,
            id,
            Some(Instant::now() + Duration::from_secs(30)),
            on_step,
        )
        .await
        {
            Seen::Result(_) => {}
            Seen::Error(message) => return env_failed(message),
            Seen::Cancelled => return DriveEnd::Cancelled,
            Seen::Disconnected => return DriveEnd::Disconnected,
            Seen::TimedOut => return env_failed("initialize timed out"),
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return DriveEnd::Cancelled;
    }
    let (session_id, session_rpc) = if resume_session.is_empty() {
        let new_id = next_rpc();
        if out.send(session_new_line(new_id, &task.cwd)).is_err() {
            return DriveEnd::Disconnected;
        }
        let created = match next_matching(
            out,
            lines,
            cancel,
            stop,
            new_id,
            Some(Instant::now() + Duration::from_secs(30)),
            on_step,
        )
        .await
        {
            Seen::Result(result) => result,
            Seen::Error(message) => return env_failed(message),
            Seen::Cancelled => return DriveEnd::Cancelled,
            Seen::Disconnected => return DriveEnd::Disconnected,
            Seen::TimedOut => return env_failed("session/new timed out"),
        };
        let session_id = session_id_from_result(&created);
        if session_id.is_empty() {
            return env_failed("missing session id");
        }
        (session_id, new_id.to_string())
    } else {
        (resume_session.to_string(), "resume".into())
    };
    on_session(&session_id, &session_rpc);
    if cancel.load(Ordering::Relaxed) {
        let _ = out.send(session_cancel_line(&session_id));
        return DriveEnd::Cancelled;
    }
    if set_model && !task.model.is_empty() {
        let set_id = next_rpc();
        if out
            .send(session_set_model_line(set_id, &session_id, &task.model))
            .is_err()
        {
            return DriveEnd::Disconnected;
        }
        match next_matching(
            out,
            lines,
            cancel,
            stop,
            set_id,
            Some(Instant::now() + Duration::from_secs(30)),
            on_step,
        )
        .await
        {
            Seen::Result(_) => {}
            Seen::Error(message) => {
                return DriveEnd::Failed {
                    reason: "model_rejected".into(),
                    message,
                };
            }
            Seen::Cancelled => {
                let _ = out.send(session_cancel_line(&session_id));
                return DriveEnd::Cancelled;
            }
            Seen::Disconnected => return DriveEnd::Disconnected,
            Seen::TimedOut => {
                return DriveEnd::Failed {
                    reason: "model_rejected".into(),
                    message: "session/set_model timed out".into(),
                };
            }
        }
    }
    let prompt_id = next_rpc();
    if out
        .send(session_prompt_line(prompt_id, &session_id, &task.prompt))
        .is_err()
    {
        return DriveEnd::Disconnected;
    }
    loop {
        match next_matching(out, lines, cancel, stop, prompt_id, None, on_step).await {
            Seen::Result(_) => {
                return DriveEnd::Completed {
                    session_id: session_id.clone(),
                };
            }
            Seen::Error(message) => {
                return DriveEnd::Failed {
                    reason: "prompt_failed".into(),
                    message,
                };
            }
            Seen::Cancelled => {
                let _ = out.send(session_cancel_line(&session_id));
                return DriveEnd::Cancelled;
            }
            Seen::Disconnected => return DriveEnd::Disconnected,
            Seen::TimedOut => {}
        }
    }
}

fn note_step(task_id: &str, step: Step) {
    with_hub(|h| {
        let steps = h.steps.entry(task_id.to_string()).or_default();
        protocol::push_step(steps, step);
        h.dirty.insert(task_id.to_string());
    });
}

fn mark_task_running(id: &str, session_id: &str, rpc: &str) {
    with_hub(|h| {
        let Some(task) = h.tasks.iter_mut().find(|task| task.id == id) else {
            return;
        };
        schedule::mark_running(task, session_id, rpc);
        let snap = task.clone();
        let _ = store::save_task(&h.dir, &snap);
    });
}

fn claim_for(agent_id: &str) -> Option<TaskRecord> {
    with_hub(|h| {
        let index = schedule::claim_next(&mut h.tasks, agent_id, now_ms())?;
        let task = h.tasks[index].clone();
        h.cancel
            .entry(task.id.clone())
            .or_insert_with(|| Arc::new(AtomicBool::new(false)));
        let _ = store::save_task(&h.dir, &task);
        Some(task)
    })
}

fn cancel_flag(id: &str) -> Arc<AtomicBool> {
    with_hub(|h| {
        h.cancel
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(AtomicBool::new(false)))
            .clone()
    })
}

fn apply_end(id: &str, end: DriveEnd) {
    let (dir, dropped) = with_hub(|h| {
        let snap = {
            let Some(task) = h.tasks.iter_mut().find(|task| task.id == id) else {
                return (h.dir.clone(), Vec::new());
            };
            if is_terminal(&task.status) {
                return (h.dir.clone(), Vec::new());
            }
            let now = now_ms();
            match &end {
                DriveEnd::Completed { session_id } => {
                    task.status = "completed".into();
                    if !session_id.is_empty() {
                        task.session_id = session_id.clone();
                    }
                    task.finished_at_ms = Some(now);
                    task.unreachable = false;
                }
                DriveEnd::Failed { reason, message } => {
                    task.status = "failed".into();
                    task.failure_reason = Some(reason.clone());
                    task.error = Some(message.clone());
                    task.finished_at_ms = Some(now);
                    task.unreachable = false;
                }
                DriveEnd::Cancelled => {
                    task.status = "cancelled".into();
                    task.finished_at_ms = Some(now);
                    task.unreachable = false;
                }
                DriveEnd::Disconnected => {
                    task.unreachable = true;
                    task.unreachable_at_ms = Some(now);
                }
            }
            task.clone()
        };
        let steps = h.steps.get(id).cloned().unwrap_or_default();
        let dir = h.dir.clone();
        if is_chat(&snap) {
            let finished = is_terminal(&snap.status);
            fold_chat_turn(h, &snap, &steps, &end, finished);
            if finished {
                h.tasks.retain(|task| task.id != id);
                h.steps.remove(id);
                h.dirty.remove(id);
                h.cancel.remove(id);
                h.kick.notify_waiters();
                return (dir, vec![id.to_string()]);
            }
            let _ = store::save_task(&dir, &snap);
            if !steps.is_empty() {
                let _ = store::write_steps(&dir, id, &steps);
                h.dirty.remove(id);
            }
            h.kick.notify_waiters();
            return (dir, Vec::new());
        }
        let _ = store::save_task(&dir, &snap);
        if !steps.is_empty() {
            let _ = store::write_steps(&dir, id, &steps);
            h.dirty.remove(id);
        }
        let dropped = if is_terminal(&snap.status) {
            schedule::prune_terminal(&mut h.tasks, MAX_TERMINAL)
        } else {
            Vec::new()
        };
        for dropped_id in &dropped {
            h.steps.remove(dropped_id);
            h.dirty.remove(dropped_id);
            h.cancel.remove(dropped_id);
        }
        h.kick.notify_waiters();
        (dir, dropped)
    });
    for dropped_id in dropped {
        store::delete_task_files(&dir, &dropped_id);
    }
}

/// A finished conversation turn keeps its remote session only when the prompt
/// completed. Failure, cancel, and disconnect make the next message open a
/// new remote session instead of reusing a half-finished ACP call.
fn apply_chat_end(conversation: &mut ConversationRecord, task: &TaskRecord, end: &DriveEnd) {
    match end {
        DriveEnd::Completed { session_id } => {
            let kept = if !session_id.is_empty() {
                session_id.clone()
            } else {
                task.session_id.clone()
            };
            if !kept.is_empty() {
                conversation.remote_session_id = kept;
            }
            conversation.session_stale = false;
            conversation.applied_model = task.model.clone();
            conversation.status = "idle".into();
        }
        DriveEnd::Disconnected => {
            conversation.session_stale = true;
            conversation.status = "offline".into();
        }
        DriveEnd::Failed { .. } => {
            conversation.session_stale = true;
            conversation.status = "idle".into();
        }
        DriveEnd::Cancelled => {
            if !task.session_id.is_empty() {
                conversation.session_stale = true;
            }
            conversation.status = "idle".into();
        }
    }
    conversation.updated_at_ms = now_ms();
}

fn fold_chat_turn(
    h: &mut Hub,
    task: &TaskRecord,
    steps: &[Step],
    end: &DriveEnd,
    write_transcript: bool,
) {
    let Some(conversation_id) = task.conversation_id.clone() else {
        return;
    };
    let Some(conversation) = h
        .conversations
        .iter_mut()
        .find(|conversation| conversation.id == conversation_id)
    else {
        return;
    };
    apply_chat_end(conversation, task, end);
    let saved = conversation.clone();
    let conv_dir = h.conv_dir.clone();
    let _ = store::save_conversation(&conv_dir, &saved);
    if !write_transcript {
        return;
    }
    let mut extra = Vec::new();
    for step in steps {
        extra.push(TranscriptEntry {
            turn_id: task.id.clone(),
            role: "assistant".into(),
            text: String::new(),
            step: Some(step.clone()),
            failure_reason: None,
        });
    }
    let failure = match end {
        DriveEnd::Failed { reason, .. } => Some(reason.clone()),
        DriveEnd::Cancelled => Some("cancelled".into()),
        _ => None,
    };
    if let Some(reason) = failure {
        extra.push(TranscriptEntry {
            turn_id: task.id.clone(),
            role: "failure".into(),
            text: String::new(),
            step: None,
            failure_reason: Some(reason),
        });
    }
    if !extra.is_empty() {
        let _ = store::append_transcript(&conv_dir, &conversation_id, &extra);
    }
}

/// Read the conversation at claim time. A stale or missing remote session
/// starts with `session/new`. A model change on a live session sends
/// `session/set_model` before the next prompt.
fn chat_drive_plan(task: &TaskRecord) -> (String, bool) {
    let set_if_model = !task.model.is_empty();
    if !is_chat(task) {
        return (String::new(), set_if_model);
    }
    let Some(conversation_id) = task.conversation_id.as_deref() else {
        return (String::new(), set_if_model);
    };
    with_hub(|h| {
        let Some(conversation) = h
            .conversations
            .iter()
            .find(|conversation| conversation.id == conversation_id)
        else {
            return (String::new(), set_if_model);
        };
        if conversation.session_stale || conversation.remote_session_id.is_empty() {
            return (String::new(), set_if_model);
        }
        let changed = set_if_model && task.model != conversation.applied_model;
        (conversation.remote_session_id.clone(), changed)
    })
}

fn stale_agent_conversations(agent_id: &str) {
    with_hub(|h| {
        let now = now_ms();
        let conv_dir = h.conv_dir.clone();
        for conversation in &mut h.conversations {
            if conversation.agent_id != agent_id || conversation.remote_session_id.is_empty() {
                continue;
            }
            if conversation.session_stale && conversation.status == "offline" {
                continue;
            }
            conversation.session_stale = true;
            if conversation.status != "running" {
                conversation.status = "offline".into();
            }
            conversation.updated_at_ms = now;
            let _ = store::save_conversation(&conv_dir, conversation);
        }
    });
}

async fn local_loop(stop: Arc<AtomicBool>) {
    let kick = with_hub(|h| h.kick.clone());
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Some(task) = claim_for(LOCAL_AGENT) {
            let cancel = cancel_flag(&task.id);
            let task_id = task.id.clone();
            let end = match local_agent::open().await {
                Err(reason) => DriveEnd::Failed {
                    reason: reason.clone(),
                    message: reason,
                },
                Ok(mut pipe) => {
                    let _wake = crate::wake_lock::retain_hold("fleet-local");
                    let mut on_step = |step| note_step(&task_id, step);
                    let mut on_session =
                        |sid: &str, rpc: &str| mark_task_running(&task_id, sid, rpc);
                    let end = drive(
                        &task,
                        &pipe.out_tx,
                        &mut pipe.line_rx,
                        &cancel,
                        &stop,
                        true,
                        "",
                        !task.model.is_empty(),
                        &mut on_step,
                        &mut on_session,
                    )
                    .await;
                    local_agent::shutdown(pipe).await;
                    end
                }
            };
            apply_end(&task.id, end);
            continue;
        }
        tokio::select! {
            _ = kick.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(400)) => {}
        }
    }
    with_hub(|h| h.local_running = false);
}

enum Handshake {
    Ready(WorkerModels),
    /// Socket is still open; `initialize` did not finish. `id` is the request
    /// still in flight so a late result can complete it.
    Pending {
        id: u64,
    },
    Gone,
}

fn remember_worker_models(agent_id: &str, result: &Value) {
    let (models, current_model_id) = models_from_acp_result(result);
    with_hub(|h| {
        h.models_by_agent.insert(
            agent_id.to_string(),
            WorkerModels {
                models,
                current_model_id,
            },
        );
    });
}

async fn worker_loop(
    agent_id: &str,
    out: &mpsc::UnboundedSender<String>,
    lines: &mut mpsc::UnboundedReceiver<LineEvent>,
    stop: &AtomicBool,
    mut initialized: bool,
) {
    let kick = with_hub(|h| h.kick.clone());
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !initialized {
            match handshake(out, lines, stop).await {
                Handshake::Ready(models) => {
                    with_hub(|h| {
                        h.models_by_agent.insert(agent_id.to_string(), models);
                    });
                    let _ = out.send(protocol::relay_ready_line());
                    tracing::info!(target: "fleet", agent = %agent_id, "worker handshake ready");
                    initialized = true;
                }
                Handshake::Gone => break,
                Handshake::Pending { id } => {
                    tracing::info!(target: "fleet", agent = %agent_id, "worker handshake still open");
                    let mut late: Option<Value> = None;
                    tokio::select! {
                        _ = kick.notified() => {}
                        _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                        ev = lines.recv() => {
                            match ev {
                                Some(LineEvent::Closed) | None => break,
                                Some(LineEvent::Line(line)) => match parse_incoming(&line) {
                                    InFrame::Initialize { id: req } => {
                                        let _ = out.send(protocol::initialize_result_line(req));
                                    }
                                    InFrame::Result { id: rid, result } if rid == id => {
                                        late = Some(result);
                                    }
                                    _ => {}
                                },
                            }
                        }
                    }
                    if let Some(result) = late {
                        remember_worker_models(agent_id, &result);
                        let _ = out.send(protocol::relay_ready_line());
                        tracing::info!(target: "fleet", agent = %agent_id, "worker handshake ready");
                        initialized = true;
                    }
                    continue;
                }
            }
        }
        if let Some(task) = claim_for(agent_id) {
            let cancel = cancel_flag(&task.id);
            let task_id = task.id.clone();
            let mut on_step = |step| note_step(&task_id, step);
            let mut on_session = |sid: &str, rpc: &str| mark_task_running(&task_id, sid, rpc);
            let (resume, set_model) = chat_drive_plan(&task);
            let end = drive(
                &task,
                out,
                lines,
                &cancel,
                stop,
                false,
                &resume,
                set_model,
                &mut on_step,
                &mut on_session,
            )
            .await;
            let disconnected = matches!(end, DriveEnd::Disconnected);
            apply_end(&task.id, end);
            if disconnected {
                break;
            }
            continue;
        }
        tokio::select! {
            _ = kick.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(400)) => {}
            ev = lines.recv() => {
                match ev {
                    Some(LineEvent::Closed) | None => break,
                    Some(LineEvent::Line(line)) => {
                        if let protocol::InFrame::Initialize { id } = protocol::parse_incoming(&line)
                        {
                            let _ = out.send(protocol::initialize_result_line(id));
                        }
                    }
                }
            }
        }
    }
}

async fn handshake(
    out: &mpsc::UnboundedSender<String>,
    lines: &mut mpsc::UnboundedReceiver<LineEvent>,
    stop: &AtomicBool,
) -> Handshake {
    let id = next_rpc();
    if out.send(initialize_line(id)).is_err() {
        return Handshake::Gone;
    }
    let cancel = AtomicBool::new(false);
    let mut on_step = |_: Step| {};
    match next_matching(
        out,
        lines,
        &cancel,
        stop,
        id,
        Some(Instant::now() + Duration::from_secs(30)),
        &mut on_step,
    )
    .await
    {
        Seen::Result(result) => {
            let (models, current_model_id) = models_from_acp_result(&result);
            Handshake::Ready(WorkerModels {
                models,
                current_model_id,
            })
        }
        Seen::Disconnected => Handshake::Gone,
        _ => Handshake::Pending { id },
    }
}

pub(crate) async fn accept_worker(agent_id: String, address: String, socket: WebSocket) {
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (line_tx, mut line_rx) = mpsc::unbounded_channel();
    let stop = Arc::new(AtomicBool::new(false));
    let gen = with_hub(|h| {
        if !h.workers.contains_key(&agent_id) && h.workers.len() >= MAX_WORKERS {
            return None;
        }
        h.next_gen = h.next_gen.saturating_add(1);
        let gen = h.next_gen;
        if !address.is_empty() {
            h.last_address.insert(agent_id.clone(), address);
        }
        if let Some(old) = h.workers.insert(
            agent_id.clone(),
            WorkerSlot {
                gen,
                stop: stop.clone(),
            },
        ) {
            old.stop.store(true, Ordering::Relaxed);
        }
        h.kick.notify_waiters();
        Some(gen)
    });
    let Some(gen) = gen else {
        return;
    };
    tracing::info!(target: "fleet", agent = %agent_id, "worker connected");
    let stop_pump = stop.clone();
    let pump = tokio::spawn(async move {
        ws_server::pump(socket, out_rx, line_tx, stop_pump).await;
    });
    stale_agent_conversations(&agent_id);
    let still_ours = with_hub(|h| h.workers.get(&agent_id).map(|slot| slot.gen) == Some(gen));
    if still_ours {
        worker_loop(&agent_id, &out_tx, &mut line_rx, &stop, false).await;
    }
    stop.store(true, Ordering::Relaxed);
    drop(out_tx);
    stale_agent_conversations(&agent_id);
    with_hub(|h| {
        if h.workers.get(&agent_id).map(|slot| slot.gen) == Some(gen) {
            h.workers.remove(&agent_id);
        }
    });
    let _ = pump.await;
    tracing::info!(target: "fleet", agent = %agent_id, "worker disconnected");
}

fn flush_steps() {
    let batch = with_hub(|h| {
        let dir = h.dir.clone();
        let ids: Vec<String> = h.dirty.drain().collect();
        ids.into_iter()
            .map(|id| {
                let steps = h.steps.get(&id).cloned().unwrap_or_default();
                (dir.clone(), id, steps)
            })
            .collect::<Vec<_>>()
    });
    for (dir, id, steps) in batch {
        let _ = store::write_steps(&dir, &id, &steps);
    }
}

fn expire_now() {
    let (dir, saves, dropped, wake) = with_hub(|h| {
        let before: HashMap<String, String> = h
            .tasks
            .iter()
            .map(|task| {
                (
                    task.id.clone(),
                    format!("{}:{}", task.status, task.unreachable),
                )
            })
            .collect();
        let now = now_ms();
        let created = schedule::expire_unreachable(&mut h.tasks, now, GRACE_MS);
        let chats = take_terminal_chats(&mut h.tasks);
        let dropped = schedule::prune_terminal(&mut h.tasks, MAX_TERMINAL);
        let saves: Vec<TaskRecord> = h
            .tasks
            .iter()
            .filter(|task| {
                created.iter().any(|id| id == &task.id)
                    || before.get(&task.id).map(String::as_str)
                        != Some(format!("{}:{}", task.status, task.unreachable)).as_deref()
            })
            .cloned()
            .collect();
        let mut chat_ids = Vec::new();
        for task in chats {
            let steps = h
                .steps
                .get(&task.id)
                .cloned()
                .unwrap_or_else(|| store::load_steps(&h.dir, &task.id));
            let end = DriveEnd::Failed {
                reason: task
                    .failure_reason
                    .clone()
                    .unwrap_or_else(|| "runtime_offline".into()),
                message: task.error.clone().unwrap_or_default(),
            };
            fold_chat_turn(h, &task, &steps, &end, true);
            h.steps.remove(&task.id);
            h.dirty.remove(&task.id);
            h.cancel.remove(&task.id);
            chat_ids.push(task.id);
        }
        for id in &dropped {
            h.steps.remove(id);
            h.dirty.remove(id);
            h.cancel.remove(id);
        }
        let mut dropped = dropped;
        dropped.extend(chat_ids);
        (h.dir.clone(), saves, dropped, !created.is_empty())
    });
    for task in saves {
        let _ = store::save_task(&dir, &task);
    }
    for id in dropped {
        store::delete_task_files(&dir, &id);
    }
    if wake {
        with_hub(|h| h.kick.notify_waiters());
    }
}

async fn housekeeping() {
    let mut tick = 0u32;
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        flush_steps();
        tick = tick.wrapping_add(1);
        if tick % 15 == 0 {
            expire_now();
        }
    }
}

fn stop_listener() {
    with_hub(|h| {
        if let Some(tx) = h.listen_shutdown.take() {
            let _ = tx.send(());
        }
        h.listening = false;
        for slot in h.workers.values() {
            slot.stop.store(true, Ordering::Relaxed);
        }
        h.workers.clear();
    });
}

async fn restart_listener(
    enabled: bool,
    bind: String,
    token: String,
    sample_agent: Option<String>,
) -> ListenApply {
    stop_listener();
    if !enabled {
        with_hub(|h| {
            h.enabled = false;
            h.saved_bind = bind.clone();
            h.token = token;
            h.listening = false;
            h.listen_error = None;
        });
        return ListenApply {
            listening: false,
            bind,
            error: None,
            connection_cli: None,
        };
    }
    let addr = match validate_listen(true, &bind, &token) {
        Ok(addr) => addr,
        Err(err) => {
            return ListenApply {
                listening: false,
                bind,
                error: Some(err),
                connection_cli: None,
            };
        }
    };
    let target = addr.target();
    match tokio::net::TcpListener::bind(&target).await {
        Err(err) => {
            with_hub(|h| {
                h.enabled = true;
                h.saved_bind = target.clone();
                h.token = token;
                h.listening = false;
                h.listen_error = Some(err.to_string());
            });
            ListenApply {
                listening: false,
                bind: target,
                error: Some(err.to_string()),
                connection_cli: None,
            }
        }
        Ok(listener) => {
            let (tx, rx) = oneshot::channel();
            with_hub(|h| {
                h.enabled = true;
                h.saved_bind = target.clone();
                h.token = token.clone();
                h.listening = true;
                h.listen_error = None;
                h.listen_shutdown = Some(tx);
            });
            tokio::spawn(ws_server::serve(listener, rx));
            let sample = sample_agent
                .and_then(|raw| protocol::remote_agent_id(&raw).ok())
                .unwrap_or_else(|| "worker-1".into());
            tracing::info!(target: "fleet", bind = %target, "fleet listening");
            ListenApply {
                listening: true,
                bind: target,
                error: None,
                connection_cli: Some(worker_command(&addr, &sample, &token)),
            }
        }
    }
}

/// Read task files and, when listening is enabled, open the socket.
pub async fn restore_and_listen() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let dir = store::tasks_dir();
    let conv_dir = store::conversations_dir();
    let mut tasks = store::load_tasks(&dir);
    schedule::mark_restored_unreachable(&mut tasks, now_ms());
    let mut conversations = store::load_conversations(&conv_dir);
    let interrupted: Vec<String> = tasks
        .iter()
        .filter(|task| is_chat(task) && task.unreachable)
        .filter_map(|task| task.conversation_id.clone())
        .collect();
    for conversation in &mut conversations {
        if conversation.status == "running" || interrupted.iter().any(|id| id == &conversation.id) {
            conversation.session_stale = true;
            conversation.status = "offline".into();
            let _ = store::save_conversation(&conv_dir, conversation);
        }
    }
    let finished_chats = take_terminal_chats(&mut tasks);
    for task in &finished_chats {
        let _ = store::delete_task_files(&dir, &task.id);
    }
    for task in &tasks {
        let _ = store::save_task(&dir, task);
    }
    with_hub(|h| {
        h.dir = dir;
        h.conv_dir = conv_dir;
        h.tasks = tasks;
        h.conversations = conversations;
        h.local_running = true;
    });
    let stop = Arc::new(AtomicBool::new(false));
    tokio::spawn(local_loop(stop));
    tokio::spawn(housekeeping());
    let settings = crate::store::load_settings_async().await;
    let bind = if settings.fleet_bind.trim().is_empty() {
        DEFAULT_BIND.to_string()
    } else {
        settings.fleet_bind
    };
    if settings.fleet_listen_enabled {
        let _ = restart_listener(true, bind, settings.fleet_token, None).await;
    } else {
        with_hub(|h| {
            h.enabled = false;
            h.saved_bind = bind;
            h.token = settings.fleet_token;
            h.listening = false;
        });
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineDto {
    pub agent_id: String,
    pub online: bool,
    pub local: bool,
    pub address: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetStatus {
    pub enabled: bool,
    pub saved_bind: String,
    pub listening: bool,
    pub listen_error: Option<String>,
    pub token_last4: String,
    pub machines: Vec<MachineDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDto {
    pub id: String,
    pub agent_id: String,
    pub cwd: String,
    pub preview: String,
    pub status: String,
    pub error: Option<String>,
    pub failure_reason: Option<String>,
    pub created_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub session_id: String,
    pub retry_of: Option<String>,
    pub unreachable: bool,
    pub model: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceDto {
    pub id: String,
    pub agent_id: String,
    pub cwd: String,
    pub prompt: String,
    pub status: String,
    pub error: Option<String>,
    pub failure_reason: Option<String>,
    pub session_id: String,
    pub unreachable: bool,
    pub model: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetModelDto {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetModelsDto {
    pub models: Vec<FleetModelDto>,
    pub current_model_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenApply {
    pub listening: bool,
    pub bind: String,
    pub error: Option<String>,
    pub connection_cli: Option<String>,
}

fn task_dto(task: &TaskRecord) -> TaskDto {
    TaskDto {
        id: task.id.clone(),
        agent_id: task.agent_id.clone(),
        cwd: task.cwd.clone(),
        preview: preview_text(&task.prompt),
        status: task.status.clone(),
        error: task.error.clone(),
        failure_reason: task.failure_reason.clone(),
        created_at_ms: task.created_at_ms,
        finished_at_ms: task.finished_at_ms,
        session_id: task.session_id.clone(),
        retry_of: task.retry_of.clone(),
        unreachable: task.unreachable,
        model: task.model.clone(),
    }
}

fn check_dispatch(
    agent_id: &str,
    cwd: &str,
    prompt: &str,
    model: &str,
) -> Result<(String, String, String, String), String> {
    let agent = dispatch_agent_id(agent_id).map_err(|_| "empty_agent".to_string())?;
    if !remote_cwd_ok(cwd) {
        return Err("cwd_not_absolute".into());
    }
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("empty_prompt".into());
    }
    let model = normalize_model_id(model).map_err(|_| "invalid_model".to_string())?;
    Ok((agent, cwd.trim().to_string(), prompt.to_string(), model))
}

#[tauri::command]
pub fn fleet_status() -> FleetStatus {
    with_hub(|h| {
        let mut ids: Vec<String> = Vec::new();
        ids.push(LOCAL_AGENT.into());
        for task in &h.tasks {
            if !ids.iter().any(|id| id == &task.agent_id) {
                ids.push(task.agent_id.clone());
            }
        }
        for id in h.workers.keys() {
            if !ids.iter().any(|have| have == id) {
                ids.push(id.clone());
            }
        }
        for conversation in &h.conversations {
            if !ids.iter().any(|have| have == &conversation.agent_id) {
                ids.push(conversation.agent_id.clone());
            }
        }
        let machines = ids
            .into_iter()
            .map(|id| {
                let address = if id == LOCAL_AGENT {
                    String::new()
                } else {
                    h.last_address.get(&id).cloned().unwrap_or_default()
                };
                MachineDto {
                    online: if id == LOCAL_AGENT {
                        h.local_running
                    } else {
                        h.workers.contains_key(&id)
                    },
                    local: id == LOCAL_AGENT,
                    address,
                    agent_id: id,
                }
            })
            .collect();
        FleetStatus {
            enabled: h.enabled,
            saved_bind: h.saved_bind.clone(),
            listening: h.listening,
            listen_error: h.listen_error.clone(),
            token_last4: token_last4(&h.token),
            machines,
        }
    })
}

#[tauri::command]
pub fn fleet_tasks() -> Vec<TaskDto> {
    with_hub(|h| {
        let mut tasks = h.tasks.clone();
        tasks.retain(|task| !is_chat(task));
        tasks.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms));
        tasks.iter().map(task_dto).collect()
    })
}

#[tauri::command]
pub fn fleet_task_trace(id: String) -> Result<TraceDto, String> {
    let (task, steps, dir) = with_hub(|h| {
        let task = h.tasks.iter().find(|task| task.id == id)?.clone();
        let steps = h.steps.get(&id).cloned();
        Some((task, steps, h.dir.clone()))
    })
    .ok_or_else(|| "not_found".to_string())?;
    let steps = steps.unwrap_or_else(|| store::load_steps(&dir, &task.id));
    Ok(TraceDto {
        id: task.id,
        agent_id: task.agent_id,
        cwd: task.cwd,
        prompt: task.prompt,
        status: task.status,
        error: task.error,
        failure_reason: task.failure_reason,
        session_id: task.session_id,
        unreachable: task.unreachable,
        model: task.model,
        steps,
    })
}

/// Ask the local Atlas CLI which models it advertises, over ACP.
///
/// `initialize` is enough when the result already lists models. Otherwise a
/// throwaway `session/new` is cancelled before the process exits. This does
/// not use the worker socket and does not write `config.toml`.
#[tauri::command]
pub async fn fleet_models() -> Result<FleetModelsDto, String> {
    static GATE: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    let _hold = GATE
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let mut pipe = local_agent::open().await?;
    let listed = probe_models(&pipe.out_tx, &mut pipe.line_rx).await;
    local_agent::shutdown(pipe).await;
    if let Err(err) = &listed {
        tracing::warn!(target: "fleet", "model probe: {err}");
    }
    listed
}

async fn probe_models(
    out: &mpsc::UnboundedSender<String>,
    lines: &mut mpsc::UnboundedReceiver<LineEvent>,
) -> Result<FleetModelsDto, String> {
    let init_id = next_rpc();
    if out.send(initialize_line(init_id)).is_err() {
        return Err("probe_failed".into());
    }
    let init = read_rpc(out, lines, init_id, 45).await?;
    let (models, current) = models_from_acp_result(&init);
    if !models.is_empty() {
        return Ok(models_dto(models, current));
    }
    let cwd = probe_cwd();
    let new_id = next_rpc();
    if out.send(session_new_line(new_id, &cwd)).is_err() {
        return Err("probe_failed".into());
    }
    let created = read_rpc(out, lines, new_id, 30).await?;
    let session_id = session_id_from_result(&created);
    if !session_id.is_empty() {
        let _ = out.send(session_cancel_line(&session_id));
    }
    let (models, current) = models_from_acp_result(&created);
    Ok(models_dto(models, current))
}

async fn read_rpc(
    out: &mpsc::UnboundedSender<String>,
    lines: &mut mpsc::UnboundedReceiver<LineEvent>,
    id: u64,
    secs: u64,
) -> Result<Value, String> {
    let cancel = AtomicBool::new(false);
    let stop = AtomicBool::new(false);
    let mut on_step = |_: Step| {};
    match next_matching(
        out,
        lines,
        &cancel,
        &stop,
        id,
        Some(Instant::now() + Duration::from_secs(secs)),
        &mut on_step,
    )
    .await
    {
        Seen::Result(result) => Ok(result),
        Seen::Error(message) => Err(message),
        Seen::TimedOut => Err("timed_out".into()),
        Seen::Cancelled | Seen::Disconnected => Err("probe_failed".into()),
    }
}

fn models_dto(models: Vec<protocol::ListedModel>, current_model_id: String) -> FleetModelsDto {
    FleetModelsDto {
        models: models
            .into_iter()
            .map(|model| FleetModelDto {
                id: model.id,
                name: model.name,
            })
            .collect(),
        current_model_id,
    }
}

fn probe_cwd() -> String {
    let settings = crate::store::load_settings();
    let home = crate::paths::resolve_agent_grok_home(&settings.session_data_mode);
    if home.is_absolute() && home.is_dir() {
        return home.to_string_lossy().into_owned();
    }
    let temp = std::env::temp_dir();
    if temp.is_absolute() && temp.is_dir() {
        return temp.to_string_lossy().into_owned();
    }
    if cfg!(windows) {
        "C:\\".into()
    } else {
        "/".into()
    }
}

#[tauri::command]
pub fn fleet_dispatch(
    agent_id: String,
    cwd: String,
    prompt: String,
    model: String,
) -> Result<TaskDto, String> {
    let (agent, cwd, prompt, model) = check_dispatch(&agent_id, &cwd, &prompt, &model)?;
    let mut task = schedule::new_task(
        &uuid::Uuid::new_v4().simple().to_string(),
        &agent,
        &cwd,
        &prompt,
        now_ms(),
    );
    task.model = model;
    let dto = task_dto(&task);
    with_hub(|h| {
        let _ = store::save_task(&h.dir, &task);
        h.tasks.push(task);
        h.kick.notify_waiters();
    });
    Ok(dto)
}

#[tauri::command]
pub fn fleet_cancel(id: String) -> Result<(), String> {
    let dropped = with_hub(|h| {
        let queued = {
            let task = h
                .tasks
                .iter_mut()
                .find(|task| task.id == id)
                .ok_or_else(|| "not_found".to_string())?;
            if is_terminal(&task.status) {
                return Err("already_finished".to_string());
            }
            if task.status != "queued" {
                None
            } else {
                task.status = "cancelled".into();
                task.finished_at_ms = Some(now_ms());
                Some(task.clone())
            }
        };
        let Some(snap) = queued else {
            h.cancel
                .entry(id)
                .or_insert_with(|| Arc::new(AtomicBool::new(false)))
                .store(true, Ordering::Relaxed);
            return Ok(Vec::new());
        };
        let steps = h.steps.get(&snap.id).cloned().unwrap_or_default();
        if is_chat(&snap) {
            fold_chat_turn(h, &snap, &steps, &DriveEnd::Cancelled, true);
        } else {
            let _ = store::save_task(&h.dir, &snap);
        }
        let chats = take_terminal_chats(&mut h.tasks);
        let mut dropped = schedule::prune_terminal(&mut h.tasks, MAX_TERMINAL);
        for chat in chats {
            h.steps.remove(&chat.id);
            h.cancel.remove(&chat.id);
            dropped.push(chat.id);
        }
        for dropped_id in &dropped {
            h.steps.remove(dropped_id);
            h.cancel.remove(dropped_id);
        }
        Ok(dropped)
    })?;
    let dir = with_hub(|h| h.dir.clone());
    for dropped_id in dropped {
        store::delete_task_files(&dir, &dropped_id);
    }
    Ok(())
}

#[tauri::command]
pub async fn fleet_listen_apply(
    enabled: bool,
    bind: String,
    token: String,
    sample_agent_id: Option<String>,
) -> Result<ListenApply, String> {
    let mut token = token.trim().to_string();
    if enabled && token.is_empty() {
        token = new_token();
    }
    let addr = validate_listen(enabled, bind.trim(), &token)?;
    let bind = addr.target();
    let mut settings = crate::store::load_settings_async().await;
    settings.fleet_listen_enabled = enabled;
    settings.fleet_bind = bind.clone();
    settings.fleet_token = token.clone();
    crate::store::save_settings_async(&settings).await?;
    Ok(restart_listener(enabled, bind, token, sample_agent_id).await)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationDto {
    pub id: String,
    pub agent_id: String,
    pub cwd: String,
    pub model: String,
    pub remote_session_id: String,
    pub session_stale: bool,
    pub title: String,
    pub status: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationTraceDto {
    pub id: String,
    pub agent_id: String,
    pub cwd: String,
    pub model: String,
    pub remote_session_id: String,
    pub session_stale: bool,
    pub title: String,
    pub status: String,
    pub online: bool,
    pub waiting: bool,
    pub entries: Vec<TranscriptEntry>,
    pub live_steps: Vec<Step>,
}

fn conversation_dto(conversation: &ConversationRecord) -> ConversationDto {
    ConversationDto {
        id: conversation.id.clone(),
        agent_id: conversation.agent_id.clone(),
        cwd: conversation.cwd.clone(),
        model: conversation.model.clone(),
        remote_session_id: conversation.remote_session_id.clone(),
        session_stale: conversation.session_stale,
        title: conversation.title.clone(),
        status: conversation.status.clone(),
        created_at_ms: conversation.created_at_ms,
        updated_at_ms: conversation.updated_at_ms,
    }
}

fn latest_conversation<'a>(
    items: &'a [ConversationRecord],
    agent: &str,
    cwd: Option<&str>,
) -> Option<&'a ConversationRecord> {
    items
        .iter()
        .filter(|conversation| {
            conversation.agent_id == agent && cwd.map(|cwd| conversation.cwd == cwd).unwrap_or(true)
        })
        .max_by_key(|conversation| conversation.updated_at_ms)
}

fn blank_conversation(agent_id: String) -> ConversationDto {
    ConversationDto {
        id: String::new(),
        agent_id,
        cwd: String::new(),
        model: String::new(),
        remote_session_id: String::new(),
        session_stale: false,
        title: String::new(),
        status: "idle".into(),
        created_at_ms: 0,
        updated_at_ms: 0,
    }
}

#[tauri::command]
pub fn fleet_conversations() -> Vec<ConversationDto> {
    with_hub(|h| {
        let mut items = h.conversations.clone();
        items.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        items.iter().map(conversation_dto).collect()
    })
}

/// Open the newest conversation for a remote machine. An empty cwd returns
/// that conversation, or a blank draft when the machine has none yet.
/// A cwd creates one when that directory has no conversation.
#[tauri::command]
pub fn fleet_conversation_open(
    agent_id: String,
    cwd: Option<String>,
) -> Result<ConversationDto, String> {
    let agent = protocol::remote_agent_id(&agent_id).map_err(|_| "empty_agent".to_string())?;
    let cwd = cwd.unwrap_or_default();
    let cwd = cwd.trim().to_string();
    with_hub(|h| {
        if cwd.is_empty() {
            if let Some(conversation) = latest_conversation(&h.conversations, &agent, None) {
                return Ok(conversation_dto(conversation));
            }
            return Ok(blank_conversation(agent));
        }
        if !remote_cwd_ok(&cwd) {
            return Err("cwd_not_absolute".into());
        }
        if let Some(conversation) =
            latest_conversation(&h.conversations, &agent, Some(cwd.as_str()))
        {
            return Ok(conversation_dto(conversation));
        }
        let now = now_ms();
        let conversation = ConversationRecord {
            id: uuid::Uuid::new_v4().simple().to_string(),
            agent_id: agent,
            cwd,
            model: String::new(),
            remote_session_id: String::new(),
            session_stale: false,
            applied_model: String::new(),
            title: String::new(),
            created_at_ms: now,
            updated_at_ms: now,
            status: "idle".into(),
        };
        store::save_conversation(&h.conv_dir, &conversation)?;
        let dto = conversation_dto(&conversation);
        h.conversations.push(conversation);
        Ok(dto)
    })
}

/// Always starts a new conversation. An existing directory match stays as history.
#[tauri::command]
pub fn fleet_conversation_create(agent_id: String, cwd: String) -> Result<ConversationDto, String> {
    let agent = protocol::remote_agent_id(&agent_id).map_err(|_| "empty_agent".to_string())?;
    let cwd = cwd.trim().to_string();
    if !remote_cwd_ok(&cwd) {
        return Err("cwd_not_absolute".into());
    }
    with_hub(|h| {
        if !h.workers.contains_key(&agent) {
            return Err("machine_offline".into());
        }
        let now = now_ms();
        let conversation = ConversationRecord {
            id: uuid::Uuid::new_v4().simple().to_string(),
            agent_id: agent,
            cwd,
            model: String::new(),
            remote_session_id: String::new(),
            session_stale: false,
            applied_model: String::new(),
            title: String::new(),
            created_at_ms: now,
            updated_at_ms: now,
            status: "idle".into(),
        };
        store::save_conversation(&h.conv_dir, &conversation)?;
        let dto = conversation_dto(&conversation);
        h.conversations.push(conversation);
        Ok(dto)
    })
}

#[tauri::command]
pub fn fleet_conversation_send(
    id: String,
    prompt: String,
    model: String,
) -> Result<ConversationDto, String> {
    let model = normalize_model_id(&model).map_err(|_| "invalid_model".to_string())?;
    let prompt = prompt.trim().to_string();
    if prompt.is_empty() {
        return Err("empty_prompt".into());
    }
    if id.trim().is_empty() {
        return Err("not_found".into());
    }
    with_hub(|h| {
        let now = now_ms();
        let task_id = uuid::Uuid::new_v4().simple().to_string();
        let (agent_id, cwd, title) = {
            let conversation = h
                .conversations
                .iter_mut()
                .find(|conversation| conversation.id == id)
                .ok_or_else(|| "not_found".to_string())?;
            if !remote_cwd_ok(&conversation.cwd) {
                return Err("cwd_not_absolute".into());
            }
            if !h.workers.contains_key(&conversation.agent_id) {
                return Err("machine_offline".into());
            }
            conversation.model = model.clone();
            conversation.status = "running".into();
            conversation.updated_at_ms = now;
            if conversation.title.is_empty() {
                conversation.title = preview_text(&prompt);
            }
            (
                conversation.agent_id.clone(),
                conversation.cwd.clone(),
                conversation.title.clone(),
            )
        };
        let mut task = schedule::new_task(&task_id, &agent_id, &cwd, &prompt, now);
        task.kind = "chat".into();
        task.conversation_id = Some(id.clone());
        task.model = model;
        let conversation = h
            .conversations
            .iter()
            .find(|conversation| conversation.id == id)
            .cloned()
            .ok_or_else(|| "not_found".to_string())?;
        store::save_conversation(&h.conv_dir, &conversation)?;
        store::append_transcript(
            &h.conv_dir,
            &id,
            &[TranscriptEntry {
                turn_id: task_id,
                role: "user".into(),
                text: prompt,
                step: None,
                failure_reason: None,
            }],
        )?;
        let _ = store::save_task(&h.dir, &task);
        h.tasks.push(task);
        h.kick.notify_waiters();
        Ok(ConversationDto {
            title,
            ..conversation_dto(&conversation)
        })
    })
}

#[tauri::command]
pub fn fleet_conversation_trace(id: String) -> Result<ConversationTraceDto, String> {
    let packed = with_hub(|h| {
        let conversation = h
            .conversations
            .iter()
            .find(|conversation| conversation.id == id)?
            .clone();
        let live_task = h.tasks.iter().find(|task| {
            task.conversation_id.as_deref() == Some(id.as_str()) && !is_terminal(&task.status)
        });
        let live_task_id = live_task.map(|task| task.id.clone());
        let live_steps = live_task_id
            .as_ref()
            .and_then(|task_id| h.steps.get(task_id).cloned());
        let queued = h.tasks.iter().any(|task| {
            task.conversation_id.as_deref() == Some(id.as_str()) && task.status == "queued"
        });
        let waiting = queued && schedule::agent_busy(&h.tasks, &conversation.agent_id);
        let online = h.workers.contains_key(&conversation.agent_id);
        Some((
            conversation,
            live_steps,
            live_task_id,
            waiting,
            online,
            h.dir.clone(),
            h.conv_dir.clone(),
        ))
    })
    .ok_or_else(|| "not_found".to_string())?;
    let (conversation, live_steps, live_task_id, waiting, online, dir, conv_dir) = packed;
    let entries = store::load_transcript(&conv_dir, &conversation.id);
    let live_steps = live_steps.unwrap_or_else(|| {
        live_task_id
            .as_deref()
            .map(|task_id| store::load_steps(&dir, task_id))
            .unwrap_or_default()
    });
    Ok(ConversationTraceDto {
        id: conversation.id,
        agent_id: conversation.agent_id,
        cwd: conversation.cwd,
        model: conversation.model,
        remote_session_id: conversation.remote_session_id,
        session_stale: conversation.session_stale,
        title: conversation.title,
        status: conversation.status,
        online,
        waiting,
        entries,
        live_steps,
    })
}

/// Drop one remote machine from this computer's roster.
///
/// Tasks and conversations stored here are deleted. An open socket is told
/// to stop, so the row disappears until that worker connects again.
#[tauri::command]
pub fn fleet_machine_remove(agent_id: String) -> Result<(), String> {
    let agent = match protocol::remote_agent_id(&agent_id) {
        Ok(id) => id,
        Err(err) if err.contains("reserved") => return Err("local_agent".into()),
        Err(_) => return Err("empty_agent".into()),
    };
    let (dir, conv_dir, task_ids, conversation_ids) = with_hub(|h| {
        if let Some(slot) = h.workers.remove(&agent) {
            slot.stop.store(true, Ordering::Relaxed);
        }
        h.last_address.remove(&agent);
        h.models_by_agent.remove(&agent);
        let task_ids: Vec<String> = h
            .tasks
            .iter()
            .filter(|task| task.agent_id == agent)
            .map(|task| task.id.clone())
            .collect();
        for id in &task_ids {
            if let Some(flag) = h.cancel.get(id) {
                flag.store(true, Ordering::Relaxed);
            }
            h.steps.remove(id);
            h.dirty.remove(id);
            h.cancel.remove(id);
        }
        h.tasks.retain(|task| task.agent_id != agent);
        let conversation_ids: Vec<String> = h
            .conversations
            .iter()
            .filter(|conversation| conversation.agent_id == agent)
            .map(|conversation| conversation.id.clone())
            .collect();
        h.conversations
            .retain(|conversation| conversation.agent_id != agent);
        h.kick.notify_waiters();
        (
            h.dir.clone(),
            h.conv_dir.clone(),
            task_ids,
            conversation_ids,
        )
    });
    for id in task_ids {
        store::delete_task_files(&dir, &id);
    }
    for id in conversation_ids {
        store::delete_conversation_files(&conv_dir, &id);
    }
    Ok(())
}

#[tauri::command]
pub fn fleet_worker_models(agent_id: String) -> Result<FleetModelsDto, String> {
    let agent = protocol::remote_agent_id(&agent_id).map_err(|_| "empty_agent".to_string())?;
    Ok(with_hub(|h| {
        h.models_by_agent
            .get(&agent)
            .map(|listed| models_dto(listed.models.clone(), listed.current_model_id.clone()))
            .unwrap_or_else(|| models_dto(Vec::new(), String::new()))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remove_rejects_this_machine() {
        assert_eq!(
            fleet_machine_remove("local".into()).unwrap_err(),
            "local_agent"
        );
        assert_eq!(
            fleet_machine_remove("  ".into()).unwrap_err(),
            "empty_agent"
        );
    }

    #[test]
    fn dispatch_rejects_relative_cwd_without_touching_disk() {
        let err = check_dispatch("box", "relative/path", "hello", "").unwrap_err();
        assert_eq!(err, "cwd_not_absolute");
        let ok = check_dispatch("box", "/data/proj", "hello", " grok-4.7 ").unwrap();
        assert_eq!(ok.3, "grok-4.7");
        assert_eq!(
            check_dispatch("box", "/data/proj", "hello", "bad\nid").unwrap_err(),
            "invalid_model"
        );
        assert!(super::protocol::token_matches(
            "secret-token",
            "secret-token"
        ));
        assert!(token_last4("secret-token").len() <= 4);
        assert_ne!(token_last4("secret-token"), "secret-token");
    }

    #[tokio::test]
    async fn fake_cli_runs_a_task_to_completed() {
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let (line_tx, mut line_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                let value: Value = serde_json::from_str(&line).unwrap();
                let method = value.get("method").and_then(|m| m.as_str()).unwrap_or("");
                let id = value.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                if method == "session/prompt" {
                    let _ = line_tx.send(LineEvent::Line(
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "done-step" }
                                }
                            }
                        })
                        .to_string(),
                    ));
                }
                let result = if method == "session/new" {
                    json!({ "sessionId": "sess-1" })
                } else {
                    json!({ "ok": true })
                };
                let _ = line_tx.send(LineEvent::Line(
                    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
                ));
            }
        });
        let task = schedule::new_task("t", "local", "/data/proj", "say hi", 1);
        let steps = Arc::new(Mutex::new(Vec::new()));
        let steps_bg = steps.clone();
        let mut on_step = move |step| {
            steps_bg.lock().unwrap().push(step);
        };
        let mut on_session = |_: &str, _: &str| {};
        let end = drive(
            &task,
            &out_tx,
            &mut line_rx,
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            true,
            "",
            !task.model.is_empty(),
            &mut on_step,
            &mut on_session,
        )
        .await;
        match end {
            DriveEnd::Completed { session_id } => assert_eq!(session_id, "sess-1"),
            other => panic!("unexpected {other:?}"),
        }
        let saved = steps.lock().unwrap();
        assert!(saved.iter().any(|step| step.text.contains("done-step")));
        assert!(!saved.iter().any(|step| step.text.contains("jsonrpc")));
    }

    #[tokio::test]
    async fn chosen_model_is_set_before_the_prompt() {
        let methods = Arc::new(Mutex::new(Vec::new()));
        let (out_tx, mut line_rx) = scripted_cli(methods.clone(), false);
        let mut task = schedule::new_task("t", "local", "/data/proj", "say hi", 1);
        task.model = "grok-4.7".into();
        let mut on_step = |_: Step| {};
        let mut on_session = |_: &str, _: &str| {};
        let end = drive(
            &task,
            &out_tx,
            &mut line_rx,
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            true,
            "",
            !task.model.is_empty(),
            &mut on_step,
            &mut on_session,
        )
        .await;
        assert!(matches!(end, DriveEnd::Completed { .. }));
        assert_eq!(
            methods.lock().unwrap().as_slice(),
            [
                "initialize",
                "session/new",
                "session/set_model",
                "session/prompt"
            ]
        );
    }

    #[tokio::test]
    async fn rejected_model_stops_before_the_prompt() {
        let methods = Arc::new(Mutex::new(Vec::new()));
        let (out_tx, mut line_rx) = scripted_cli(methods.clone(), true);
        let mut task = schedule::new_task("t", "local", "/data/proj", "say hi", 1);
        task.model = "missing".into();
        let mut on_step = |_: Step| {};
        let mut on_session = |_: &str, _: &str| {};
        let end = drive(
            &task,
            &out_tx,
            &mut line_rx,
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            true,
            "",
            !task.model.is_empty(),
            &mut on_step,
            &mut on_session,
        )
        .await;
        match end {
            DriveEnd::Failed { reason, .. } => assert_eq!(reason, "model_rejected"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            methods.lock().unwrap().as_slice(),
            ["initialize", "session/new", "session/set_model"]
        );
    }

    fn scripted_cli(
        methods: Arc<Mutex<Vec<String>>>,
        reject_model: bool,
    ) -> (
        mpsc::UnboundedSender<String>,
        mpsc::UnboundedReceiver<LineEvent>,
    ) {
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let (line_tx, line_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                let value: Value = serde_json::from_str(&line).unwrap();
                let method = value
                    .get("method")
                    .and_then(|item| item.as_str())
                    .unwrap_or("")
                    .to_string();
                if method.is_empty() {
                    continue;
                }
                methods.lock().unwrap().push(method.clone());
                let id = value.get("id").and_then(|item| item.as_u64()).unwrap_or(0);
                if reject_model && method == "session/set_model" {
                    let _ = line_tx.send(LineEvent::Line(
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32602, "message": "unknown model" }
                        })
                        .to_string(),
                    ));
                    continue;
                }
                let result = if method == "session/new" {
                    json!({ "sessionId": "sess-1" })
                } else {
                    json!({ "ok": true })
                };
                let _ = line_tx.send(LineEvent::Line(
                    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
                ));
            }
        });
        (out_tx, line_rx)
    }

    #[tokio::test]
    async fn resumed_chat_skips_session_new() {
        let methods = Arc::new(Mutex::new(Vec::new()));
        let (out_tx, mut line_rx) = scripted_cli(methods.clone(), false);
        let mut task = schedule::new_task("t", "box", "/data/proj", "again", 1);
        task.kind = "chat".into();
        task.model = "grok-4.7".into();
        let mut on_step = |_: Step| {};
        let mut on_session = |_: &str, _: &str| {};
        let end = drive(
            &task,
            &out_tx,
            &mut line_rx,
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            false,
            "sess-keep",
            false,
            &mut on_step,
            &mut on_session,
        )
        .await;
        match end {
            DriveEnd::Completed { session_id } => assert_eq!(session_id, "sess-keep"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(methods.lock().unwrap().as_slice(), ["session/prompt"]);
    }

    #[tokio::test]
    async fn resumed_model_change_sets_model_without_session_new() {
        let methods = Arc::new(Mutex::new(Vec::new()));
        let (out_tx, mut line_rx) = scripted_cli(methods.clone(), false);
        let mut task = schedule::new_task("t", "box", "/data/proj", "again", 1);
        task.kind = "chat".into();
        task.model = "grok-4.7".into();
        let mut on_step = |_: Step| {};
        let mut on_session = |_: &str, _: &str| {};
        let end = drive(
            &task,
            &out_tx,
            &mut line_rx,
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            false,
            "sess-keep",
            true,
            &mut on_step,
            &mut on_session,
        )
        .await;
        assert!(matches!(end, DriveEnd::Completed { .. }));
        assert_eq!(
            methods.lock().unwrap().as_slice(),
            ["session/set_model", "session/prompt"]
        );
    }

    #[tokio::test]
    async fn resumed_prompt_disconnect_does_not_open_another_session() {
        let methods = Arc::new(Mutex::new(Vec::new()));
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let (line_tx, mut line_rx) = mpsc::unbounded_channel();
        let methods_bg = methods.clone();
        tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                let value: Value = serde_json::from_str(&line).unwrap();
                let method = value
                    .get("method")
                    .and_then(|item| item.as_str())
                    .unwrap_or("")
                    .to_string();
                if method.is_empty() {
                    continue;
                }
                methods_bg.lock().unwrap().push(method.clone());
                if method == "session/prompt" {
                    let _ = line_tx.send(LineEvent::Closed);
                    break;
                }
            }
        });
        let task = schedule::new_task("t", "box", "/data/proj", "again", 1);
        let mut on_step = |_: Step| {};
        let mut on_session = |_: &str, _: &str| {};
        let end = drive(
            &task,
            &out_tx,
            &mut line_rx,
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            false,
            "sess-keep",
            false,
            &mut on_step,
            &mut on_session,
        )
        .await;
        assert!(matches!(end, DriveEnd::Disconnected));
        assert_eq!(methods.lock().unwrap().as_slice(), ["session/prompt"]);
    }

    #[test]
    fn prompt_failure_and_disconnect_stale_the_remote_session() {
        let mut conversation = ConversationRecord {
            id: "c".into(),
            agent_id: "box".into(),
            cwd: "/data/proj".into(),
            model: "grok".into(),
            remote_session_id: "sess".into(),
            session_stale: false,
            applied_model: "grok".into(),
            title: String::new(),
            created_at_ms: 1,
            updated_at_ms: 1,
            status: "running".into(),
        };
        let mut task = schedule::new_task("t", "box", "/data/proj", "again", 2);
        task.model = "other".into();
        task.session_id = "sess".into();
        apply_chat_end(
            &mut conversation,
            &task,
            &DriveEnd::Failed {
                reason: "prompt_failed".into(),
                message: "no".into(),
            },
        );
        assert!(conversation.session_stale);
        assert_eq!(conversation.status, "idle");
        assert_eq!(conversation.applied_model, "grok");

        conversation.session_stale = false;
        conversation.status = "running".into();
        apply_chat_end(&mut conversation, &task, &DriveEnd::Disconnected);
        assert!(conversation.session_stale);
        assert_eq!(conversation.status, "offline");

        apply_chat_end(
            &mut conversation,
            &task,
            &DriveEnd::Completed {
                session_id: "sess-2".into(),
            },
        );
        assert!(!conversation.session_stale);
        assert_eq!(conversation.remote_session_id, "sess-2");
        assert_eq!(conversation.applied_model, "other");
        assert_eq!(conversation.status, "idle");

        conversation.remote_session_id = "sess-2".into();
        conversation.session_stale = false;
        task.session_id.clear();
        apply_chat_end(&mut conversation, &task, &DriveEnd::Cancelled);
        assert!(!conversation.session_stale);
        assert_eq!(conversation.remote_session_id, "sess-2");

        task.session_id = "sess-2".into();
        apply_chat_end(&mut conversation, &task, &DriveEnd::Cancelled);
        assert!(conversation.session_stale);
    }

    #[test]
    fn conversation_open_rejects_a_relative_cwd() {
        let err = fleet_conversation_open("box".into(), Some("relative/path".into())).unwrap_err();
        assert_eq!(err, "cwd_not_absolute");
    }

    #[test]
    fn conversation_create_rejects_a_relative_cwd() {
        let err = fleet_conversation_create("box".into(), "relative/path".into()).unwrap_err();
        assert_eq!(err, "cwd_not_absolute");
    }

    #[test]
    fn conversation_create_rejects_an_offline_machine() {
        let err =
            fleet_conversation_create("missing-worker".into(), "/data/proj".into()).unwrap_err();
        assert_eq!(err, "machine_offline");
    }
}
