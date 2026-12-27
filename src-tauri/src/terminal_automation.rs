//! SSH and JumpServer share an interactive, human-owned PTY. The MCP has no write primitive.
//! The foreground UI consumes a current proposal once. Only queries meeting
//! the host's relaxed policy can bypass the per-command confirmation dialog.
#[path = "terminal_policy.rs"]
mod policy;
#[path = "sftp/mod.rs"]
pub mod sftp;
use crate::browser_automation::{mcp, routes};
use axum::{
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JumpProfile {
    pub host: String,
    pub user: String,
    pub port: u16,
    #[serde(default, rename = "legacyHostKey")]
    pub legacy_host_key: bool,
    #[serde(default, rename = "keyPath")]
    pub key_path: Option<String>,
    #[serde(default, rename = "sshAlias")]
    pub ssh_alias: Option<String>,
}

impl JumpProfile {
    pub fn argv(&self) -> Result<Vec<String>, String> {
        if let Some(alias) = &self.ssh_alias {
            if !crate::ssh_remote::is_safe_ssh_alias(alias)
                || alias != &self.host
                || self.key_path.is_some()
                || !self.user.is_empty()
                || self.port != 0
            {
                return Err("INVALID_SSH_ALIAS".into());
            }
        }
        let host_ok = self.host.parse::<std::net::IpAddr>().is_ok()
            || (self.host.len() <= 253
                && self.host.split('.').all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }));
        if self.ssh_alias.is_none()
            && (!host_ok
                || self.port == 0
                || self.user.is_empty()
                || self.user.len() > 128
                || self.user.starts_with('-')
                || !self
                    .user
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b)))
        {
            return Err("INVALID_SSH_PROFILE".into());
        }
        let mut args: Vec<_> = [
            "-tt",
            "-o",
            "BatchMode=no",
            "-o",
            "PermitLocalCommand=no",
            "-o",
            "RemoteCommand=none",
            "-o",
            "ControlMaster=no",
            "-o",
            "StrictHostKeyChecking=ask",
            "-o",
            "ControlPath=none",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "ForwardAgent=no",
            "-o",
            "EscapeChar=none",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        if let Some(alias) = &self.ssh_alias {
            // Resolve HostName, User, Port, IdentityFile and ProxyJump through
            // the user's OpenSSH config, including Host * and Include rules.
            if self.legacy_host_key {
                args.extend(["-o".into(), "HostKeyAlgorithms=+ssh-rsa".into()]);
            }
            args.extend(["--".into(), alias.clone()]);
            return Ok(args);
        }
        args.extend(["-F".into(), "none".into()]);
        if let Some(path) = &self.key_path {
            let file = std::path::Path::new(path);
            if !file.is_absolute()
                || path.chars().any(char::is_control)
                || path.contains('%')
                || path.starts_with(r"\\")
                || path.starts_with("//")
                || !file.is_file()
            {
                return Err("INVALID_IDENTITY_FILE".into());
            }
            args.extend([
                "-o".into(),
                "PreferredAuthentications=publickey".into(),
                "-o".into(),
                "IdentitiesOnly=yes".into(),
                "-i".into(),
                path.clone(),
            ]);
        } else {
            args.extend([
                "-o".into(),
                "PreferredAuthentications=keyboard-interactive,password".into(),
                "-o".into(),
                "PasswordAuthentication=yes".into(),
                "-o".into(),
                "KbdInteractiveAuthentication=yes".into(),
            ]);
        }
        // Append only for a gateway the user opted into. Modern algorithms
        // remain preferred and user authentication stays password-based.
        if self.legacy_host_key {
            args.extend(["-o".into(), "HostKeyAlgorithms=+ssh-rsa".into()]);
        }
        args.extend([
            "-p".into(),
            self.port.to_string(),
            "-l".into(),
            self.user.clone(),
            "--".into(),
            self.host.clone(),
        ]);
        Ok(args)
    }
}

#[derive(Default)]
struct State {
    // chat -> (project, MCP process token)
    clients: HashMap<String, (String, String)>,
    terminals: HashMap<String, Terminal>,
    // One bounded timeline per chat, retained across PTY reconnects.
    timelines: HashMap<String, Timeline>,
    connections: HashMap<String, ConnectionPrompt>,
    // Reconnects in the same chat/window can see previous decisions, without
    // writing commands to disk or including them in the MCP response.
    histories: HashMap<(String, String, String), Vec<History>>,
}
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
#[derive(Clone, Default)]
struct History(Arc<Mutex<Vec<Value>>>);
impl History {
    fn push(&self, mut row: Value) {
        let mut rows = self.0.lock();
        if rows.len() >= 100 {
            rows.remove(0);
        }
        row["at"] = json!(chrono::Utc::now().timestamp_millis());
        rows.push(row);
    }

    fn record(&self, grant: &Grant) {
        if let Some(p) = &grant.pending {
            self.push(json!({"kind":"pending", "id":p.id, "asset":grant.asset,
                "mode":grant.mode, "command":policy::history_line(&p.line)}));
        }
    }

    fn finish(&self, id: &str, kind: &str, automatic: bool) {
        let mut rows = self.0.lock();
        if let Some(row) = rows.iter_mut().rev().find(|r| r["id"] == id) {
            row["kind"] = json!(kind);
            row["automatic"] = json!(automatic);
            row["at"] = json!(chrono::Utc::now().timestamp_millis());
        }
    }
    fn cancel(&self, g: &Grant, reason: &str) {
        if let Some(p) = &g.pending {
            self.finish(&p.id, reason, false);
        }
    }
}
const TRACE_LIMIT: usize = 256;
type Timeline = Arc<Mutex<VecDeque<Value>>>;

// Kept separate from command history. Neither the PTY handle nor the MCP
// authorization ID is a diagnostic identifier. Never accept free-form text.
struct Trace {
    terminal: String,
    events: Timeline,
}

impl Trace {
    fn new(events: Timeline) -> Self {
        Self {
            terminal: uuid(),
            events,
        }
    }

    fn record(&self, event: &'static str, grant: Option<&Grant>) {
        let mut rows = self.events.lock();
        if rows.len() == TRACE_LIMIT {
            rows.pop_front();
        }
        rows.push_back(json!({
            "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "terminal": self.terminal, "event": event,
            "mode": grant.map(|g| g.mode.as_str()),
            "interaction": grant.map(|g| g.interaction),
            "paused": grant.map(|g| g.pause_reason.is_some()),
        }));
    }
}

pub(crate) fn session_diagnostics(chat: &str) -> Value {
    let timeline = STATE.lock().timelines.get(chat).cloned();
    let events = timeline.map(|t| t.lock().clone()).unwrap_or_default();
    json!({"schemaVersion":1, "scope":"currentProcess", "capacity":TRACE_LIMIT, "events":events})
}

struct Terminal {
    trace: Trace,
    profile: Option<JumpProfile>,
    files: Option<sftp::Connection>,
    owner: String,
    chat: String,
    view_seq: u64,
    grant: Option<Grant>,
    history: History,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum Interaction {
    #[default]
    Ready,
    Editing,
    AwaitPrompt,
    Sensitive,
    VerifyTarget,
}

struct Grant {
    interaction: Interaction,
    // Short, private overlap for split prompts. Never exposed through MCP.
    probe: String,
    discard_line: bool,
    fresh_line: bool,
    prompt_owner: Option<String>,
    id: String,
    project: String,
    pause_reason: Option<&'static str>,
    query_ready: bool,
    chat: String,
    asset: String,
    mode: String,
    heartbeat: Instant,
    cursor: u64,
    output: String,
    pending: Option<Proposal>,
    decision: &'static str,
}
struct Proposal {
    id: String,
    line: String,
    created: Instant,
}
fn uuid() -> String {
    Uuid::new_v4().to_string()
}

impl Terminal {
    fn clear(&mut self) {
        if let Some(g) = self.grant.take() {
            self.history.cancel(&g, "cancelled");
            self.history.push(json!({"kind":"revoke","asset":g.asset}));
        }
    }
    // Keep consent only on this exact PTY. Old requests, cursors and
    // outstanding waits cannot cross a visibility boundary.
    fn pause(&mut self) {
        self.pause_for("VIEW_PAUSED");
    }

    fn pause_for(&mut self, event: &'static str) {
        if let Some(g) = self.grant.as_mut().filter(|g| g.pause_reason.is_none()) {
            self.history.cancel(g, "cancelled");
            g.pause_reason = Some(event);
            g.cancel("idle");
            g.output.clear();
            self.trace.record(event, Some(g));
        }
    }

    fn status(&mut self, project: Option<&str>) {
        self.expire();
        let Some(project) = project else {
            self.pause_for("CONTEXT_PAUSED");
            return;
        };
        if let Some(g) = &mut self.grant {
            if g.project != project {
                self.pause_for("PROJECT_PAUSED");
                return;
            }
            if g.pause_reason.is_some() {
                g.output.clear();
                g.pause_reason = None;
                self.trace.record("RESUMED", Some(g));
            }
            g.heartbeat = Instant::now();
        }
    }

    fn expire(&mut self) {
        if self.grant.as_ref().is_some_and(|g| {
            g.pause_reason.is_none() && g.heartbeat.elapsed() > Duration::from_secs(6)
        }) {
            self.pause_for("HEARTBEAT_PAUSED");
        }
        if let Some(g) = &mut self.grant {
            if g.pending
                .as_ref()
                .is_some_and(|p| p.created.elapsed() > Duration::from_secs(60))
            {
                self.history.cancel(g, "expired");
                g.cancel("expired");
                self.trace.record("PROPOSAL_EXPIRED", Some(g));
            }
        }
    }
    fn manual_input(&mut self, data: &str) {
        let Some(g) = &mut self.grant else { return };
        let was_ready = g.interaction == Interaction::Ready;
        self.history.cancel(g, "cancelled");
        g.cancel("changed");
        g.query_ready = false;
        g.fresh_line = false;
        g.output.clear();
        // A pasted line with trailing text is still being edited. Never send
        // into a partial command, even if its echo looks like a prompt.
        if !matches!(
            g.interaction,
            Interaction::VerifyTarget | Interaction::Sensitive
        ) {
            g.interaction = if data.ends_with(['\r', '\n', '\x03']) {
                Interaction::AwaitPrompt
            } else {
                Interaction::Editing
            };
            if was_ready {
                self.trace.record("MANUAL_INPUT", Some(g));
            }
        }
    }

    fn observe(&mut self, data: &str) {
        self.expire();
        let Some(g) = &mut self.grant else { return };
        if g.pending.is_some() {
            self.history.cancel(g, "cancelled");
            g.cancel("changed");
        }
        g.cursor += 1;
        if g.interaction == Interaction::VerifyTarget {
            return;
        }

        // Scan new bytes with bounded overlap, including when hidden. Keep
        // private output separate from the buffer exposed to the agent.
        g.fresh_line |= data.contains('\n');
        g.probe.push_str(data);
        let lower = output_plain(&g.probe).to_ascii_lowercase();
        let start = g
            .probe
            .floor_char_boundary(g.probe.len().saturating_sub(512));
        g.probe.drain(..start);
        let target = [
            "opt>",
            "[host]",
            "资产列表",
            "connection closed",
            "logout\n",
            "last login:",
        ]
        .iter()
        .any(|v| lower.contains(v));
        let sensitive = [
            "password:",
            "password for ",
            "passphrase",
            "verification code",
            "one-time password",
            "密码",
            "验证码",
            "private key-----",
            "multifactor authentication",
        ]
        .iter()
        .any(|v| lower.contains(v));
        let prompt = lower.trim_end_matches(' ').ends_with(['$', '#', '%', '❯']);
        g.query_ready = prompt;
        // Compare the user@host part of common POSIX prompts. A password
        // exchange without a known matching prompt requires human verification.
        let owner = prompt.then(|| prompt_owner(&lower)).flatten();
        let changed = g
            .prompt_owner
            .as_deref()
            .zip(owner)
            .is_some_and(|(old, new)| old != new);
        if target || changed {
            g.interaction = Interaction::VerifyTarget;
            self.trace.record("TARGET_CHANGED", Some(g));
            g.probe.clear();
        } else if sensitive {
            if g.interaction != Interaction::Sensitive {
                g.interaction = Interaction::Sensitive;
                self.trace.record("SENSITIVE_PAUSED", Some(g));
            }
            g.probe.clear();
        }
        if g.interaction != Interaction::Ready {
            g.output.clear();
            // Require a fresh line after Enter or authentication. Never
            // return the chunk that contained the prompt or manual echo.
            if matches!(
                g.interaction,
                Interaction::AwaitPrompt | Interaction::Sensitive
            ) && prompt
                && g.fresh_line
                && (g.interaction != Interaction::Sensitive
                    || (owner.is_some() && g.prompt_owner.as_deref() == owner))
            {
                g.interaction = Interaction::Ready;
                self.trace.record("PROMPT_READY", Some(g));
                g.prompt_owner = owner.map(str::to_owned);
                g.probe.clear();
                g.discard_line = false;
            }
            return;
        }
        if let Some(owner) = owner {
            g.prompt_owner = Some(owner.to_owned());
        }
        if g.pause_reason.is_some() {
            return;
        }
        let data = if g.discard_line {
            let Some((_, rest)) = data.split_once('\n') else {
                return;
            };
            g.discard_line = false;
            rest
        } else {
            data
        };
        g.output.push_str(data);
        const MAX: usize = 24576;
        if g.output.len() > MAX {
            // Never expose the suffix of a truncated line.
            let start = g.output.floor_char_boundary(g.output.len() - MAX);
            if let Some(i) = g.output[start..].find('\n') {
                g.output.drain(..start + i + 1);
            } else {
                g.output.clear();
                g.discard_line = true;
                self.trace.record("OUTPUT_TRUNCATED", Some(g));
            }
        }
    }
    fn decide(
        &mut self,
        chat: &str,
        request: &str,
        action: &str,
    ) -> Result<Option<String>, String> {
        let approve = matches!(action, "approve" | "auto");
        self.expire();
        let g = self
            .grant
            .as_mut()
            .filter(|g| {
                g.pause_reason.is_none()
                    && g.interaction == Interaction::Ready
                    && g.chat == chat
                    && matches!(g.mode.as_str(), "confirm" | "relaxed")
            })
            .ok_or("NOT_BOUND")?;
        if !g.pending.as_ref().is_some_and(|p| p.id == request) {
            return Err("STALE".into());
        }
        if action == "auto" && !g.can_auto() {
            return Err("DENIED".into());
        }
        let p = g.pending.take().ok_or("STALE")?;
        if approve {
            g.query_ready = false;
        }
        self.history.finish(
            &p.id,
            if approve { "approve" } else { "reject" },
            action == "auto",
        );
        g.cancel(if approve { "sending" } else { "rejected" });
        Ok(approve.then(|| format!("{}\r", p.line)))
    }
    fn snapshot(&self) -> Value {
        let grant = self.grant.as_ref().map(|g| {
            json!({"chat":g.chat,"asset":g.asset,"mode":g.mode,"paused":g.pause_reason.is_some(),"interaction":g.interaction,
            "revision":g.revision(),
            "pending":g.pending.as_ref().map(|p|json!({"id":p.id,"command":p.line,"automatic":g.can_auto()}))})
        });
        json!({"grant":grant})
    }
}

impl Grant {
    fn revision(&self) -> String {
        format!("{}:{}", self.id, self.cursor)
    }
    fn can_auto(&self) -> bool {
        self.pause_reason.is_none()
            && self.interaction == Interaction::Ready
            && self.mode == "relaxed"
            && self.query_ready
            && self
                .pending
                .as_ref()
                .is_some_and(|p| policy::query(&p.line))
    }
    fn cancel(&mut self, decision: &'static str) {
        self.pending = None;
        self.decision = decision;
        self.cursor += 1;
    }
    fn status(&self) -> Value {
        json!({"interaction":self.interaction,"paused":self.pause_reason.is_some(),"pauseReason":self.pause_reason,"terminalId":self.id,"asset":self.asset,"mode":self.mode,"cursor":self.cursor,"decision":self.decision,"automatic":self.can_auto()})
    }
    fn propose(&mut self, req: &Request) -> Result<(), String> {
        if self.interaction != Interaction::Ready {
            return Err("TERMINAL_BUSY".into());
        }
        let line = req.command.as_deref().unwrap_or_default();
        if !matches!(self.mode.as_str(), "confirm" | "relaxed")
            || self.pending.is_some()
            || self.decision == "sending"
            || req.cursor != Some(self.cursor)
            || line.trim().is_empty()
            || line.len() > 1024
            || !line.bytes().all(|b| (32..=126).contains(&b))
        {
            return Err("DENIED_OR_STALE".into());
        }
        self.pending = Some(Proposal {
            id: uuid(),
            line: line.into(),
            created: Instant::now(),
        });
        self.cursor += 1;
        self.decision = "pending";
        Ok(())
    }
}

pub fn register(sid: &str, owner: String, chat: String, profile: &JumpProfile) {
    let mut state = STATE.lock();
    let gateway = format!(
        "{}@[{}]:{}",
        profile.user,
        profile.host.to_ascii_lowercase(),
        profile.port
    );
    // Reuse a closed session's log on reconnect, never a live sibling's.
    let State {
        terminals,
        histories,
        ..
    } = &mut *state;
    let logs = histories
        .entry((owner.clone(), chat.clone(), gateway))
        .or_default();
    let history = logs
        .iter()
        .find(|log| {
            !terminals
                .values()
                .any(|t| Arc::ptr_eq(&t.history.0, &log.0))
        })
        .cloned()
        .unwrap_or_else(|| {
            let log = History::default();
            logs.push(log.clone());
            log
        });
    let trace = Trace::new(state.timelines.entry(chat.clone()).or_default().clone());
    trace.record("PTY_OPENED", None);
    state.terminals.insert(
        sid.into(),
        Terminal {
            trace,
            profile: Some(profile.clone()),
            files: None,
            owner,
            chat,
            view_seq: 0,
            grant: None,
            history,
        },
    );
}
pub fn check_owner(sid: &str, label: &str) -> Result<(), String> {
    if STATE
        .lock()
        .terminals
        .get(sid)
        .is_some_and(|t| t.owner != label)
    {
        return Err("NOT_BOUND".into());
    }
    Ok(())
}
pub fn close(sid: &str) {
    if let Some(mut t) = STATE.lock().terminals.remove(sid) {
        t.trace.record("PTY_CLOSED", t.grant.as_ref());
        t.clear();
    }
}
pub fn observe(sid: &str, data: &str) {
    if let Some(t) = STATE.lock().terminals.get_mut(sid) {
        t.observe(data);
    }
}
pub fn manual_input(sid: &str, data: &str) {
    if let Some(t) = STATE.lock().terminals.get_mut(sid) {
        t.manual_input(data);
    }
}
impl State {
    fn pause(&mut self, chat: &str) {
        self.connections.remove(chat);
        for t in self.terminals.values_mut().filter(|t| t.chat == chat) {
            t.files = None;
            t.pause();
        }
    }

    // UI status requests run on the blocking pool and can arrive out of order.
    fn check_view(&mut self, sid: &str, owner: &str, chat: &str, seq: u64) -> Result<(), String> {
        let t = self.owner(sid, owner)?;
        if t.chat != chat || seq < t.view_seq {
            return Err("STALE".into());
        }
        if seq > t.view_seq {
            // A remount can win the race against the old view's cleanup.
            // Invalidate its pending proposal even when pause arrives last.
            t.expire();
            t.pause();
            t.files = None;
            t.view_seq = seq;
        }
        Ok(())
    }

    fn release(&mut self, chat: &str) {
        for t in self.terminals.values_mut() {
            if t.grant.as_ref().is_some_and(|g| g.chat == chat) {
                t.clear();
            }
        }
    }
    fn owner(&mut self, sid: &str, owner: &str) -> Result<&mut Terminal, String> {
        self.terminals
            .get_mut(sid)
            .filter(|t| t.owner == owner)
            .ok_or_else(|| "NOT_BOUND".into())
    }
    fn valid(&self, chat: &str, ctx: &Context) -> bool {
        ctx.1.as_deref() == Some(chat)
            && self.clients.get(chat).is_some_and(|(project, _)| {
                ctx.0.as_deref().unwrap_or(crate::store::GENERAL_PROJECT_ID) == project
            })
    }
}
pub fn pause(chat: &str) {
    STATE.lock().pause(chat);
}

pub fn close_chat(app: &AppHandle, chat: &str) {
    use tauri::Emitter;
    let ids: Vec<String> = {
        let mut state = STATE.lock();
        state.release(chat);
        state.connections.remove(chat);
        state.timelines.remove(chat);
        state.histories.retain(|(_, id, _), _| id != chat);
        state.clients.remove(chat);
        state
            .terminals
            .iter()
            .filter(|(_, t)| t.chat == chat)
            .map(|(sid, _)| sid.clone())
            .collect()
    };
    for sid in ids {
        let _ = crate::pty_host::kill(&sid);
    }
    let _ = app.emit("jump-terminal://closed", chat);
}
pub fn disconnect(chat: &str) {
    let mut state = STATE.lock();
    state.pause(chat);
    state.clients.remove(chat);
}

type Context = (Option<String>, Option<String>);
fn context(app: &AppHandle) -> Context {
    app.state::<Arc<crate::session_manager::SessionManager>>()
        .current_context_ids()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Control {
    pub action: String,
    pub chat: String,
    pub sid: String,
    view_seq: u64,
    asset: Option<String>,
    request_id: Option<String>,
}

impl Control {
    pub fn needs_session_check(&self) -> bool {
        matches!(
            self.action.as_str(),
            "read" | "confirm" | "relaxed" | "approve" | "auto" | "resume"
        ) || (self.action == "status"
            && STATE.lock().terminals.get(&self.sid).is_some_and(|t| {
                t.grant.as_ref().is_some_and(|g| {
                    g.pause_reason.is_some()
                        || g.heartbeat.elapsed() > Duration::from_secs(6)
                        || self.view_seq > t.view_seq
                })
            }))
    }
}

pub fn control(app: &AppHandle, owner: &str, req: Control) -> Result<Value, String> {
    let Control {
        action,
        chat,
        sid,
        view_seq,
        asset,
        request_id,
    } = req;
    if matches!(action.as_str(), "approve" | "auto" | "reject") {
        let approve = action != "reject";
        let decide = || {
            let ctx = context(app);
            let mut state = STATE.lock();
            state.check_view(&sid, owner, &chat, view_seq)?;
            if !state.valid(&chat, &ctx) {
                return Err("NOT_BOUND".to_string());
            }
            state
                .owner(&sid, owner)?
                .decide(&chat, request_id.as_deref().ok_or("STALE")?, &action)
        };
        if approve {
            // Serialize with human input. Consume only after acquiring the writer.
            let mut consumed = false;
            let result = crate::pty_host::write_checked(&sid, || {
                let line = decide()?.ok_or("STALE")?;
                consumed = true;
                Ok(line)
            });
            if !consumed {
                return result.map(|_| Value::Null);
            }
            let mut state = STATE.lock();
            if let Some(t) = state.terminals.get_mut(&sid) {
                if let Some(id) = request_id.as_deref() {
                    t.history.finish(
                        id,
                        if result.is_ok() { "sent" } else { "failed" },
                        action == "auto",
                    );
                }
                if let Some(g) = t.grant.as_mut().filter(|g| g.decision == "sending") {
                    if result.is_ok() {
                        g.cancel("sent");
                        t.trace.record("COMMAND_SENT", Some(g));
                    } else {
                        g.cancel("failed");
                        g.interaction = Interaction::VerifyTarget;
                        t.trace.record("WRITE_FAILED", Some(g));
                        g.output.clear();
                    }
                }
            }
            result?;
        } else {
            decide()?;
        }
        return Ok(Value::Null);
    }
    let ctx = context(app);
    let mut state = STATE.lock();
    state.check_view(&sid, owner, &chat, view_seq)?;
    let valid = state.valid(&chat, &ctx);
    let project = ctx.0.as_deref().unwrap_or(crate::store::GENERAL_PROJECT_ID);
    let t = state.owner(&sid, owner)?;
    if action == "resume" {
        t.check_resume(request_id.as_deref())?;
    }
    t.update(action, asset, valid.then_some(project))
}

impl Terminal {
    fn check_resume(&self, revision: Option<&str>) -> Result<(), String> {
        let g = self.grant.as_ref().ok_or("NOT_BOUND")?;
        if revision != Some(g.revision().as_str()) {
            return Err("STALE".into());
        }
        Ok(())
    }

    fn update(
        &mut self,
        action: String,
        asset: Option<String>,
        project: Option<&str>,
    ) -> Result<Value, String> {
        let t = self;
        t.expire();
        match action.as_str() {
            "revoke" => {
                if let Some(g) = &t.grant {
                    t.trace.record("USER_REVOKED", Some(g));
                }
                t.clear();
            }
            "pause" => t.pause(),
            "status" => t.status(project),
            "history" | "clearHistory" => {
                let mut rows = t.history.0.lock();
                if action == "clearHistory" {
                    rows.clear();
                }
                return Ok(json!({"history":*rows}));
            }
            "read" | "confirm" | "relaxed" | "resume" => {
                let project = project.ok_or("NOT_BOUND")?;
                let asset = asset.unwrap_or_default();
                if asset.is_empty()
                    || asset.len() > 128
                    || !asset
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._:@-".contains(&b))
                {
                    return Err("INVALID_ASSET".into());
                }
                // A target confirmation keeps the existing policy. It cannot
                // recreate a revoked grant or replay a proposal on a new host.
                let event = match (action.as_str(), t.grant.is_some()) {
                    ("resume", _) => "TARGET_CONFIRMED",
                    (_, true) => "GRANT_UPDATED",
                    _ => "GRANTED",
                };
                let mode = if action == "resume" {
                    t.grant
                        .as_ref()
                        .filter(|g| {
                            g.pause_reason.is_none()
                                && g.project == project
                                && g.interaction != Interaction::Ready
                        })
                        .ok_or("STALE")?
                        .mode
                        .clone()
                } else {
                    action
                };
                if let Some(g) = &t.grant {
                    t.history.cancel(g, "cancelled");
                }
                t.history.push(json!({"kind":mode,"asset":asset}));
                t.grant = Some(Grant {
                    id: uuid(),
                    project: project.into(),
                    pause_reason: None,
                    interaction: Interaction::Ready,
                    probe: String::new(),
                    discard_line: false,
                    fresh_line: false,
                    prompt_owner: None,
                    query_ready: true,
                    asset,
                    chat: t.chat.clone(),
                    mode,
                    cursor: 0,
                    output: String::new(),
                    heartbeat: Instant::now(),
                    pending: None,
                    decision: "idle",
                });
                t.trace.record(event, t.grant.as_ref());
            }
            _ => return Err("NOT_BOUND".into()),
        }
        Ok(t.snapshot())
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    action: String,
    terminal_id: Option<String>,
    cursor: Option<u64>,
    command: Option<String>,
    name: Option<String>,
}

fn prompt_owner(text: &str) -> Option<&str> {
    let line = text.rsplit('\n').next()?.trim_start_matches('[');
    let owner = line.split([' ', ':', ']', '$', '#', '%', '❯']).next()?;
    let (user, host) = owner.split_once('@')?;
    (!user.is_empty() && !host.is_empty()).then_some(owner)
}

fn output_plain(raw: &str) -> String {
    let mut text = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    for b in chars.by_ref() {
                        if ('@'..='~').contains(&b) {
                            break;
                        }
                    }
                }
                Some(']' | 'P' | '_' | '^') => {
                    let mut esc = false;
                    for b in chars.by_ref() {
                        if b == '\x07' || (esc && b == '\\') {
                            break;
                        }
                        esc = b == '\x1b';
                    }
                }
                _ => {}
            },
            '\n' | '\t' => text.push(c),
            _ if !c.is_control() => text.push(c),
            _ => {}
        }
    }
    text
}

fn output_tail(raw: &str) -> String {
    output_plain(raw)
        .lines()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            if [
                "cookie",
                "authorization",
                "bearer ",
                "secret",
                "password",
                "passwd",
                "token",
                "api_key",
                "api-key",
                "apikey",
                "private key",
                "ssh-rsa",
                "ssh-ed25519",
            ]
            .iter()
            .any(|k| lower.contains(k))
            {
                "[redacted]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl State {
    fn action(
        &mut self,
        token: &str,
        ctx: &Context,
        req: &Request,
        timeout: bool,
    ) -> Result<Option<Value>, String> {
        let (chat, _) = self
            .clients
            .iter()
            .find(|(_, (_, key))| key == token)
            .ok_or("NOT_BOUND")?;
        if !self.valid(chat, ctx) {
            return Err("NOT_BOUND".into());
        }
        let mut list = vec![];
        for t in self.terminals.values_mut() {
            t.expire();
            let Some(g) = t.grant.as_mut().filter(|g| {
                &g.chat == chat
                    && ctx.0.as_deref().unwrap_or(crate::store::GENERAL_PROJECT_ID) == g.project
            }) else {
                continue;
            };
            if req.action == "terminal_list" {
                list.push(g.status());
                continue;
            }
            if Some(&g.id) != req.terminal_id.as_ref() {
                continue;
            }
            match req.action.as_str() {
                "terminal_status" => return Ok(Some(g.status())),
                _ if g.pause_reason.is_some() => return Err("TERMINAL_BUSY".into()),
                "terminal_read" | "terminal_wait" => {
                    if req.action == "terminal_wait" && req.cursor == Some(g.cursor) && !timeout {
                        return Ok(None);
                    }
                    let mut res = g.status();
                    res["output"] = Value::String(output_tail(&g.output));
                    return Ok(Some(res));
                }
                "terminal_propose" => {
                    g.propose(req)?;
                    let res = g.status();
                    t.history.record(g);
                    return Ok(Some(res));
                }
                "terminal_stop" => {
                    let cancelled = g.pending.is_some();
                    if cancelled {
                        t.history.cancel(g, "cancelled");
                        g.cancel("cancelled");
                        t.trace.record("PROPOSAL_STOPPED", Some(g));
                    }
                    return Ok(Some(json!({"cancelled":cancelled, "revoked":false})));
                }
                _ => return Err("INVALID_ACTION".into()),
            }
        }
        if req.action == "terminal_list" {
            list.sort_by(|a, b| {
                a["asset"]
                    .as_str()
                    .cmp(&b["asset"].as_str())
                    .then_with(|| a["terminalId"].as_str().cmp(&b["terminalId"].as_str()))
            });
            Ok(Some(json!({"terminals":list})))
        } else {
            Err("NOT_BOUND".into())
        }
    }
}

// A named request is an invitation to a trusted UI. The model cannot supply
// connection settings, see saved profiles, log in, approve, or grant access.
struct ConnectionPrompt {
    id: String,
    name: String,
    created: Instant,
}

impl State {
    fn request_connection(
        &mut self,
        token: &str,
        ctx: &Context,
        req: &Request,
    ) -> Result<(String, String), String> {
        let chat = ctx.1.as_deref().ok_or("NOT_BOUND")?;
        if !self.valid(chat, ctx) || !self.clients.get(chat).is_some_and(|(_, key)| key == token) {
            return Err("NOT_BOUND".into());
        }
        let name = req.name.as_deref().unwrap_or_default().trim();
        if name.is_empty()
            || name.chars().count() > 64
            || name.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            || req.command.is_some()
            || req.cursor.is_some()
            || req.terminal_id.is_some()
        {
            return Err("INVALID_REQUEST".into());
        }
        self.connections
            .retain(|_, p| p.created.elapsed() < Duration::from_secs(60));
        if self.connections.contains_key(chat) {
            return Err("ALREADY_PENDING".into());
        }
        let id = uuid();
        self.connections.insert(
            chat.into(),
            ConnectionPrompt {
                id: id.clone(),
                name: name.into(),
                created: Instant::now(),
            },
        );
        Ok((chat.into(), id))
    }

    fn connection_name(
        &mut self,
        ctx: &Context,
        chat: &str,
        id: &str,
        consume: bool,
    ) -> Result<String, String> {
        if !self.valid(chat, ctx) {
            return Err("NOT_BOUND".into());
        }
        let p = self
            .connections
            .get(chat)
            .filter(|p| p.id == id && p.created.elapsed() < Duration::from_secs(60))
            .ok_or("STALE")?;
        let name = p.name.clone();
        if consume {
            self.connections.remove(chat);
        }
        Ok(name)
    }
}

pub fn connection_name(
    app: &AppHandle,
    chat: &str,
    id: &str,
    consume: bool,
) -> Result<String, String> {
    let ctx = context(app);
    STATE.lock().connection_name(&ctx, chat, id, consume)
}

pub async fn handle(
    app: AppHandle,
    session_token: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> Response {
    let reject =
        |status: StatusCode, error: &str| (status, Json(json!({"error":error}))).into_response();
    if let Some(status) = routes::admission(
        headers,
        body.len(),
        session_token,
        &routes::expected_hosts(),
    ) {
        return reject(status, "DENIED");
    }
    if let Ok(request) = serde_json::from_slice::<sftp::RemoteRequest>(body) {
        if request.action.starts_with("sftp_") {
            let token = std::str::from_utf8(routes::bearer_bytes(headers)).unwrap_or_default();
            return match sftp::request(token, &context(&app), request) {
                Ok(data) => Json(data).into_response(),
                Err(error) => reject(StatusCode::FORBIDDEN, &error),
            };
        }
    }
    let Ok(req) = serde_json::from_slice::<Request>(body) else {
        return reject(StatusCode::BAD_REQUEST, "INVALID_REQUEST");
    };
    let token = std::str::from_utf8(routes::bearer_bytes(headers)).unwrap_or_default();
    if req.action == "terminal_connect" {
        use tauri::Emitter;
        let ctx = context(&app);
        let request = STATE.lock().request_connection(token, &ctx, &req);
        let (chat, id) = match request {
            Ok(pair) => pair,
            Err(err) => return reject(StatusCode::FORBIDDEN, &err),
        };
        if app
            .emit("remote-terminal://request", json!({"chat":chat,"id":id}))
            .is_err()
        {
            let _ = STATE.lock().connection_name(&ctx, &chat, &id, true);
            return reject(StatusCode::SERVICE_UNAVAILABLE, "UNAVAILABLE");
        }
        return Json(json!({"status":"pending","nextStep":"Wait for the user to confirm the saved profile, log in and share the terminal. Call terminal_list to discover the grant. Do not repeat the request."})).into_response();
    }
    let start = Instant::now();
    loop {
        let ctx = context(&app);
        let result =
            STATE
                .lock()
                .action(token, &ctx, &req, start.elapsed() >= Duration::from_secs(8));
        match result {
            Ok(Some(data)) => return Json(data).into_response(),
            Err(err) => return reject(StatusCode::FORBIDDEN, &err),
            Ok(None) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

pub fn entry(chat: &str, cwd: Option<&str>) -> Option<Value> {
    let project = mcp::trusted_session_project(chat, cwd?)?;
    let node = mcp::node_executable()?;
    let url = crate::session_api::read_endpoint_file()?.url;
    let script = mcp::install_script(
        "atlas-terminal",
        "atlas-terminal-mcp.mjs",
        include_str!("../../scripts/atlas-terminal-mcp.mjs"),
    )
    .ok()?;
    let token = uuid();
    let mut state = STATE.lock();
    state.pause(chat);
    state.clients.insert(chat.into(), (project, token.clone()));
    Some(
        json!({"name":"atlas-terminal","command":node.display().to_string(),"args":[script.display().to_string()],
        "env":[{"name":"GROK_APP_TERMINAL_URL","value":url},{"name":"GROK_APP_TERMINAL_TOKEN","value":token}]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup(mode: &str) -> (State, Context, Request) {
        let mut st = State::default();
        st.clients
            .insert("chat".into(), ("project".into(), "token".into()));
        st.terminals.insert(
            "pty".into(),
            Terminal {
                trace: Trace::new(Default::default()),
                profile: None,
                files: None,
                owner: "main".into(),
                chat: "chat".into(),
                view_seq: 0,
                grant: None,
                history: History::default(),
            },
        );
        let t = st.owner("pty", "main").unwrap();
        t.observe("early login secret");
        t.grant = Some(Grant {
            id: "grant".into(),
            project: "project".into(),
            pause_reason: None,
            interaction: Interaction::Ready,
            probe: String::new(),
            discard_line: false,
            fresh_line: false,
            prompt_owner: None,
            query_ready: true,
            asset: "demo".into(),
            chat: "chat".into(),
            mode: mode.into(),
            heartbeat: Instant::now(),
            cursor: 0,
            output: String::new(),
            pending: None,
            decision: "idle",
        });
        (
            st,
            (Some("project".into()), Some("chat".into())),
            Request {
                action: "terminal_propose".into(),
                name: None,
                terminal_id: Some("grant".into()),
                cursor: Some(0),
                command: Some("cd /opt".into()),
            },
        )
    }
    #[test]
    fn remount_before_cleanup_also_invalidates_old_proposals() {
        let (mut st, ctx, req) = setup("confirm");
        st.check_view("pty", "main", "chat", 1).unwrap();
        st.owner("pty", "main").unwrap().status(Some("project"));
        let g = st.terminals["pty"].grant.as_ref().unwrap();
        let req = Request {
            terminal_id: Some(g.id.clone()),
            cursor: Some(g.cursor),
            ..req
        };
        st.action("token", &ctx, &req, false).unwrap();
        let old = st.terminals["pty"].snapshot()["grant"]["pending"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        st.check_view("pty", "main", "chat", 3).unwrap();
        st.owner("pty", "main").unwrap().status(Some("project"));
        assert!(st.check_view("pty", "main", "chat", 2).is_err());
        let t = st.owner("pty", "main").unwrap();
        assert!(t.decide("chat", &old, "approve").is_err());
        assert!(t.snapshot()["grant"]["pending"].is_null());
        assert_eq!(t.snapshot()["grant"]["asset"], "demo");
    }

    #[test]
    fn parked_chat_resumes_only_its_own_grant_with_same_id() {
        let (mut st, ctx, mut req) = setup("confirm");
        st.action("token", &ctx, &req, false).unwrap();
        let old = st.terminals["pty"].snapshot()["grant"]["pending"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        st.pause("chat");
        let t = st.owner("pty", "main").unwrap();
        t.grant.as_mut().unwrap().heartbeat -= Duration::from_secs(120);
        t.observe("background data");
        assert_eq!(t.snapshot()["grant"]["paused"], true);
        assert!(t.decide("chat", &old, "approve").is_err());
        req.action = "terminal_list".into();
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap().unwrap()["terminals"][0]["pauseReason"],
            "VIEW_PAUSED"
        );
        assert!(st.check_view("pty", "main", "different", 1).is_err());
        st.check_view("pty", "main", "chat", 3).unwrap();
        assert!(st.check_view("pty", "main", "chat", 2).is_err());
        let t = st.owner("pty", "main").unwrap();
        t.status(Some("project"));
        assert_eq!(t.snapshot()["grant"]["mode"], "confirm");
        assert!(t.decide("chat", &old, "approve").is_err());
        let id = t.grant.as_ref().unwrap().id.clone();
        assert_eq!(id, "grant");
        req.action = "terminal_read".into();
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap().unwrap()["output"],
            ""
        );
    }

    #[test]
    fn pause_preserves_consent_but_never_undoes_explicit_revoke() {
        for reason in ["revoke", "menu", "move"] {
            let (mut st, _, _) = setup("read");
            st.pause("chat");
            let t = st.owner("pty", "main").unwrap();
            match reason {
                "revoke" => {
                    t.update("revoke".into(), None, None).unwrap();
                }
                "menu" => {
                    t.observe("Op");
                    t.observe("t> ");
                }
                _ => t.status(Some("different")),
            }
            t.status(Some("project"));
            match reason {
                "revoke" => assert!(t.grant.is_none()),
                "menu" => assert_eq!(t.snapshot()["grant"]["interaction"], "verifyTarget"),
                _ => assert_eq!(t.snapshot()["grant"]["mode"], "read"),
            }
        }
    }

    #[test]
    fn alias_and_identity_are_distinct_and_do_not_weaken_host_verification() {
        let mut p: JumpProfile = serde_json::from_value(
            json!({"host":"prod_db","sshAlias":"prod_db","port":0,"user":""}),
        )
        .unwrap();
        let args = p.argv().unwrap();
        assert_eq!(&args[args.len() - 2..], ["--", "prod_db"]);
        assert!(!args
            .iter()
            .any(|a| a == "-F" || a == "-i" || a == "-l" || a == "-p"));
        p.ssh_alias = Some("-oProxyCommand=x".into());
        assert!(p.argv().is_err());
        p.ssh_alias = None;
        p.host = "example.org".into();
        p.port = 22;
        p.user = "alice".into();
        p.key_path = Some("relative".into());
        assert!(p.argv().is_err());
        let path = std::env::current_exe().unwrap().display().to_string();
        p.key_path = Some(path.clone());
        let args = p.argv().unwrap();
        assert!(args.windows(2).any(|a| a[0] == "-i" && a[1] == path));
        assert!(args
            .iter()
            .any(|a| a == "PreferredAuthentications=publickey"));
        assert!(args.iter().any(|a| a == "StrictHostKeyChecking=ask"));
        assert!(!args.iter().any(|a| a.contains("password")));
    }

    #[test]
    fn named_request_is_session_bound_single_use_and_cannot_contain_a_command() {
        let (mut st, ctx, mut r) = setup("read");
        r.name = Some("demo".into());
        assert!(st.request_connection("token", &ctx, &r).is_err());
        let r = Request {
            action: "terminal_connect".into(),
            name: Some("demo".into()),
            ..Default::default()
        };
        assert!(st.request_connection("other", &ctx, &r).is_err());
        let (chat, id) = st.request_connection("token", &ctx, &r).unwrap();
        assert!(st.request_connection("token", &ctx, &r).is_err());
        assert_eq!(st.connection_name(&ctx, &chat, &id, false).unwrap(), "demo");
        assert!(st.connection_name(&ctx, "other", &id, true).is_err());
        assert!(st.connection_name(&ctx, &chat, "fake", true).is_err());
        assert_eq!(st.connection_name(&ctx, &chat, &id, true).unwrap(), "demo");
        assert!(st.connection_name(&ctx, &chat, &id, true).is_err());
        let (_, id) = st.request_connection("token", &ctx, &r).unwrap();
        st.pause(&chat);
        assert!(st.connection_name(&ctx, &chat, &id, true).is_err());
        assert!(st.terminals["pty"]
            .grant
            .as_ref()
            .unwrap()
            .pause_reason
            .is_some());
    }

    #[test]
    fn rsa_sha1_is_an_explicit_host_only_fallback() {
        let mut saved = json!({"host":"gateway.example.org","port":52222,"user":"demo"});
        let args = |config| {
            serde_json::from_value::<JumpProfile>(config)
                .unwrap()
                .argv()
                .unwrap()
        };
        let normal = args(saved.clone());
        assert!(!normal.iter().any(|a| a.contains("ssh-rsa")));
        saved["legacyHostKey"] = json!(true);
        let compat = args(saved.clone());
        let mut expected = normal.clone();
        let i = expected.iter().position(|a| a == "-p").unwrap();
        expected.splice(i..i, ["-o".into(), "HostKeyAlgorithms=+ssh-rsa".into()]);
        assert_eq!(compat, expected);
        assert!(compat.iter().any(|a| a == "StrictHostKeyChecking=ask"));
        saved["legacyHostKey"] = json!(false);
        assert_eq!(args(saved), normal);
    }

    #[test]
    fn password_login_is_interactive_and_not_a_shell_string() {
        let mut profile = JumpProfile {
            host: "gateway.example.org".into(),
            user: "a@example.org".into(),
            port: 2222,
            legacy_host_key: false,
            key_path: None,
            ssh_alias: None,
        };
        let args = profile.argv().unwrap();
        assert_eq!(
            &args[args.len() - 6..],
            [
                "-p",
                "2222",
                "-l",
                "a@example.org",
                "--",
                "gateway.example.org"
            ]
        );
        assert!(args.contains(&"StrictHostKeyChecking=ask".into()));
        assert!(args.contains(&"BatchMode=no".into()));
        assert!(!args.iter().any(|s| s.contains("ProxyCommand")));
        for h in [
            "-V",
            "ssh://user@host",
            "host;echo",
            "localhost\n",
            "host/dir",
            "host:22",
        ] {
            profile.host = h.into();
            assert!(profile.argv().is_err());
        }
        profile.host = "::1".into();
        assert!(profile.argv().is_ok());
        profile.user = "-o".into();
        assert!(profile.argv().is_err());
        assert!(serde_json::from_value::<JumpProfile>(
            json!({"user":"a","host":"test","port":22,"password":"x"})
        )
        .is_err());
    }
    #[test]
    fn grant_requires_correct_chat_project_token_window_and_mode() {
        let (mut state, ctx, mut r) = setup("read");
        assert!(state.action("token", &ctx, &r, false).is_err());
        r.action = "terminal_read".into();
        assert!(state.action("wrong", &ctx, &r, false).is_err());
        assert!(state
            .action("token", &(None, ctx.1.clone()), &r, false)
            .is_err());
        assert!(state
            .action("token", &(ctx.0.clone(), None), &r, false)
            .is_err());
        assert!(state.owner("pty", "web-child").is_err());
        assert_eq!(
            state.action("token", &ctx, &r, false).unwrap().unwrap()["output"],
            ""
        );
        r.action = "terminal_wait".into();
        assert!(state.action("token", &ctx, &r, false).unwrap().is_none());
        state
            .owner("pty", "main")
            .unwrap()
            .observe("\x1b[32mok\x1b[0m\r\nTOKEN=1234\n\x1b]0;private\x07done");
        assert_eq!(
            state.action("token", &ctx, &r, false).unwrap().unwrap()["output"],
            "ok\n[redacted]\ndone"
        );
        r.terminal_id = Some("previous".into());
        assert!(state.action("token", &ctx, &r, false).is_err());
        state.release("chat");
        r.action = "terminal_list".into();
        assert_eq!(
            state.action("token", &ctx, &r, false).unwrap().unwrap()["terminals"],
            json!([])
        );
    }
    #[test]
    fn heartbeat_pause_preserves_policy_and_revocation_is_final() {
        let (mut st, ctx, mut req) = setup("relaxed");
        req.command = Some("pwd".into());
        st.action("token", &ctx, &req, false).unwrap();
        let t = st.owner("pty", "main").unwrap();
        t.grant.as_mut().unwrap().heartbeat -= Duration::from_secs(1800);
        t.observe("paused output");
        assert_eq!(t.snapshot()["grant"]["paused"], true);
        t.status(Some("project"));
        assert_eq!(t.snapshot()["grant"]["paused"], false);
        let g = t.grant.as_ref().unwrap();
        assert_eq!(g.id, "grant");
        assert!(g.pending.is_none() && g.output.is_empty());
        assert!(st.action("token", &ctx, &req, false).is_err());
        let t = st.owner("pty", "main").unwrap();
        t.update("revoke".into(), None, None).unwrap();
        t.status(Some("project"));
        assert!(t.grant.is_none());
    }

    #[test]
    fn manual_commands_hold_the_writer_until_a_new_prompt() {
        let (mut st, ctx, mut req) = setup("relaxed");
        req.command = Some("pwd".into());
        st.action("token", &ctx, &req, false).unwrap();
        let t = st.owner("pty", "main").unwrap();
        t.manual_input("paste\rpartial");
        t.observe("\r\npartial$ ");
        assert_eq!(t.snapshot()["grant"]["interaction"], "editing");
        assert!(t.grant.as_mut().unwrap().propose(&req).is_err());
        for input in ["\r", "\x03"] {
            t.manual_input(input);
            t.observe("echo $ ");
            assert_eq!(t.snapshot()["grant"]["interaction"], "awaitPrompt");
            t.observe("\r\n[demo@e90 ~]$ ");
            assert_eq!(t.snapshot()["grant"]["interaction"], "ready");
        }
        assert!(st.action("token", &ctx, &req, false).is_err());
        req.cursor = Some(st.terminals["pty"].grant.as_ref().unwrap().cursor);
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap().unwrap()["automatic"],
            true
        );
        req.action = "terminal_stop".into();
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap().unwrap()["cancelled"],
            true
        );
        assert_eq!(st.terminals["pty"].snapshot()["grant"]["mode"], "relaxed");
    }

    #[test]
    fn sensitive_and_menu_output_are_private_until_safe_resume() {
        let (mut st, _, _) = setup("relaxed");
        let t = st.owner("pty", "main").unwrap();
        t.observe("[demo@e90 ~]$ ");
        t.observe("Pass");
        t.observe("word: ");
        t.manual_input("secret\r");
        t.observe("hidden\r\n");
        assert_eq!(t.snapshot()["grant"]["interaction"], "sensitive");
        t.observe("[demo@e90 /]$ ");
        assert_eq!(t.snapshot()["grant"]["interaction"], "ready");
        assert!(t.grant.as_ref().unwrap().output.is_empty());
        t.observe("Opt> ");
        let old = t.grant.as_ref().unwrap().revision();
        assert!(t.check_resume(Some(&old)).is_ok());
        t.manual_input("e91\r");
        assert!(t.check_resume(Some(&old)).is_err());
        t.observe("\r\n[demo@e91 ~]$ ");
        assert_eq!(t.snapshot()["grant"]["interaction"], "verifyTarget");
        assert!(t.grant.as_ref().unwrap().output.is_empty());
        let view = t
            .update("resume".into(), Some("e91".into()), Some("project"))
            .unwrap();
        assert_eq!(view["grant"]["asset"], "e91");
        assert_eq!(view["grant"]["mode"], "relaxed");
        assert_ne!(t.grant.as_ref().unwrap().id, "grant");
        t.clear();
        assert!(t
            .update("resume".into(), Some("e91".into()), Some("project"))
            .is_err());
    }

    #[test]
    fn long_progress_stream_and_repeated_switches_keep_the_same_grant() {
        let (mut st, _, _) = setup("relaxed");
        let t = st.owner("pty", "main").unwrap();
        let chunk = "\rDownloading [======>]   70%    ".repeat(512);
        // 100 MiB of progress repainted in place, with regular UI heartbeats.
        for i in 0..(100 * 1024 * 1024 / chunk.len() + 1) {
            if i % 32 == 0 {
                t.status(Some("project"));
            }
            t.observe(&chunk);
            assert!(t.grant.as_ref().unwrap().output.len() <= 24576);
        }
        t.observe("tail\r\ncomplete");
        assert_eq!(t.grant.as_ref().unwrap().output, "complete");
        assert_eq!(
            t.trace
                .events
                .lock()
                .iter()
                .filter(|e| e["event"] == "OUTPUT_TRUNCATED")
                .count(),
            1
        );
        for _ in 0..100 {
            t.pause();
            t.status(Some("project"));
            let g = t.grant.as_ref().unwrap();
            assert_eq!(g.id, "grant");
            assert_eq!(g.mode, "relaxed");
            assert!(g.pause_reason.is_none());
        }
    }

    #[test]
    fn timeline_has_no_commands_credentials_or_handles_and_is_bounded() {
        let (mut st, ctx, req) = setup("relaxed");
        st.action("token", &ctx, &req, false).unwrap();
        let t = st.owner("pty", "main").unwrap();
        t.manual_input("private text");
        t.observe("Password: ");
        t.manual_input("secret\r");
        t.grant.as_mut().unwrap().heartbeat -= Duration::from_secs(20);
        t.status(Some("project"));
        t.observe("Opt> ");
        t.update("revoke".into(), None, None).unwrap();
        let rows = t.trace.events.lock().clone();
        let kinds: Vec<_> = rows.iter().map(|r| r["event"].as_str().unwrap()).collect();
        assert_eq!(
            kinds,
            [
                "MANUAL_INPUT",
                "SENSITIVE_PAUSED",
                "HEARTBEAT_PAUSED",
                "RESUMED",
                "TARGET_CHANGED",
                "USER_REVOKED"
            ]
        );
        let text = serde_json::to_string(&rows).unwrap();
        for private in [
            "demo",
            "grant",
            "cd /opt",
            "private text",
            "secret",
            "Password:",
            "Opt>",
        ] {
            assert!(!text.contains(private));
        }
        for _ in 0..TRACE_LIMIT + 10 {
            t.trace.record("PTY_CLOSED", None);
        }
        assert_eq!(t.trace.events.lock().len(), TRACE_LIMIT);
    }

    #[test]
    fn oversize_line_cannot_revoke_or_leak_its_suffix() {
        let (mut st, _, _) = setup("read");
        let t = st.owner("pty", "main").unwrap();
        t.observe(&"x".repeat(30000));
        t.observe("private");
        t.observe("suffix\nnormal");
        assert_eq!(t.grant.as_ref().unwrap().output, "normal");
    }

    #[test]
    fn proposal_is_single_use_and_never_an_implicit_write() {
        let (mut state, ctx, mut req) = setup("confirm");
        for line in [
            "",
            "   ",
            "a\nb",
            "a\rb",
            "\x1b[H",
            "a\tb",
            "a\u{202e}b",
            &"a".repeat(1025),
        ] {
            req.command = Some(line.into());
            assert!(state.action("token", &ctx, &req, false).is_err());
        }
        req.command = Some("cd /opt".into());
        let result = state.action("token", &ctx, &req, false).unwrap().unwrap();
        assert_eq!(result["decision"], "pending");
        assert!(state.action("token", &ctx, &req, false).is_err());
        let t = state.owner("pty", "main").unwrap();
        let id = t.snapshot()["grant"]["pending"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(t.decide("chat", "wrong", "approve").is_err());
        assert!(t.decide("other", &id, "approve").is_err());
        assert_eq!(
            t.decide("chat", &id, "approve").unwrap().unwrap(),
            "cd /opt\r"
        );
        assert!(t.decide("chat", &id, "approve").is_err());
        assert!(!t.snapshot().to_string().contains("cd /opt"));
    }
    #[test]
    fn approved_bytes_are_written_once_and_old_requests_cannot_write() {
        use crate::pty_host::{
            tests::{insert_test_session, remove_test_session},
            write_checked,
        };
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Capture {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.0.lock().extend_from_slice(data);
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let sid = uuid();
        let captured = Arc::new(Mutex::new(vec![]));
        insert_test_session(&sid, Box::new(Capture(captured.clone())));
        let (mut state, ctx, req) = setup("confirm");
        state.action("token", &ctx, &req, false).unwrap();
        let t = state.owner("pty", "main").unwrap();
        let id = t.snapshot()["grant"]["pending"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut send = |request: &str| {
            write_checked(&sid, || {
                t.decide("chat", request, "approve")?.ok_or("STALE".into())
            })
        };
        assert!(send("old").is_err());
        assert!(captured.lock().is_empty());
        send(&id).unwrap();
        assert!(send(&id).is_err());
        assert_eq!(captured.lock().as_slice(), b"cd /opt\r");
        remove_test_session(&sid);
    }
    #[test]
    fn stale_and_revoked_requests_cannot_be_approved() {
        for cause in [
            "input",
            "output",
            "timeout",
            "heartbeat",
            "menu",
            "password",
            "reject",
        ] {
            let (mut state, ctx, req) = setup("confirm");
            state.action("token", &ctx, &req, false).unwrap();
            let t = state.owner("pty", "main").unwrap();
            let id = t.snapshot()["grant"]["pending"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            match cause {
                "input" => t.manual_input("p"),
                "output" => t.observe("new data"),
                "timeout" => {
                    t.grant.as_mut().unwrap().pending.as_mut().unwrap().created -=
                        Duration::from_secs(61)
                }
                "heartbeat" => t.grant.as_mut().unwrap().heartbeat -= Duration::from_secs(7),
                "menu" => t.observe("Opt> "),
                "password" => {
                    t.observe("Pass");
                    t.observe("word: ");
                }
                _ => assert!(t.decide("chat", &id, "reject").unwrap().is_none()),
            }
            assert!(t.decide("chat", &id, "approve").is_err());
            t.status(Some("project"));
            assert_eq!(t.snapshot()["grant"]["mode"], "confirm");
            assert!(t.snapshot()["grant"]["pending"].is_null());
        }
    }

    #[test]
    fn focus_reports_preserve_pending_and_keyboard_only_cancels_proposal() {
        use crate::pty_host::{
            tests::{insert_test_session, remove_test_session},
            write_bytes,
        };
        let sid = uuid();
        insert_test_session(&sid, Box::new(std::io::sink()));
        for input in ["p", "\r", "\x03", "\x1b[A", "\x1b[Otext", "\x1b[I\r"] {
            let (mut st, ctx, req) = setup("confirm");
            st.action("token", &ctx, &req, false).unwrap();
            let t = st.terminals.remove("pty").unwrap();
            let before = t.snapshot();
            STATE.lock().terminals.insert(sid.clone(), t);
            for report in ["\x1b[O", "\x1b[I"] {
                write_bytes(&sid, report).unwrap();
                assert_eq!(STATE.lock().terminals[&sid].snapshot(), before);
            }
            write_bytes(&sid, input).unwrap();
            let g = STATE.lock().terminals.remove(&sid).unwrap().grant.unwrap();
            assert!(g.pending.is_none() && g.interaction != Interaction::Ready);
        }
        remove_test_session(&sid);
    }

    #[test]
    fn sibling_grants_have_independent_approvals_and_resume_together() {
        let (mut st, ctx, mut req) = setup("confirm");
        let (mut second, _, _) = setup("read");
        st.terminals
            .insert("second".into(), second.terminals.remove("pty").unwrap());
        let grant = |st: &mut State, sid: &str, mode: &str, asset: &str| {
            let t = st.owner(sid, "main").unwrap();
            t.update(mode.into(), Some(asset.into()), Some("project"))
                .unwrap();
            t.grant.as_ref().unwrap().id.clone()
        };
        let a = grant(&mut st, "pty", "confirm", "e90");
        let b = grant(&mut st, "second", "relaxed", "e91");
        let list = |st: &mut State| {
            st.action(
                "token",
                &ctx,
                &Request {
                    action: "terminal_list".into(),
                    ..Default::default()
                },
                false,
            )
            .unwrap()
            .unwrap()["terminals"]
                .clone()
        };
        assert_eq!(list(&mut st).as_array().unwrap().len(), 2);
        req.command = Some("pwd".into());
        req.terminal_id = Some(a.clone());
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap().unwrap()["automatic"],
            false
        );
        req.terminal_id = Some(b.clone());
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap().unwrap()["automatic"],
            true
        );
        let id = st.terminals["second"].snapshot()["grant"]["pending"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(st
            .owner("pty", "main")
            .unwrap()
            .decide("chat", &id, "approve")
            .is_err());
        let t = st.owner("second", "main").unwrap();
        assert_eq!(
            t.decide("chat", &id, "auto").unwrap().as_deref(),
            Some("pwd\r")
        );
        t.observe("second only");
        assert!(st.terminals["pty"]
            .grant
            .as_ref()
            .unwrap()
            .pending
            .is_some());
        assert!(st.terminals["pty"]
            .grant
            .as_ref()
            .unwrap()
            .output
            .is_empty());
        st.pause("chat");
        let paused = list(&mut st);
        assert_eq!(paused.as_array().unwrap().len(), 2);
        assert!(paused
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["paused"] == true));
        req.action = "terminal_read".into();
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap_err(),
            "TERMINAL_BUSY"
        );
        for sid in ["pty", "second"] {
            st.owner(sid, "main")
                .unwrap()
                .update("status".into(), None, Some("project"))
                .unwrap();
        }
        let restored = list(&mut st);
        assert_eq!(restored.as_array().unwrap().len(), 2);
        assert_eq!(restored[0]["terminalId"], a);
        assert_eq!(restored[1]["terminalId"], b);
        assert_eq!(restored[0]["decision"], "idle");
        req.action = "terminal_status".into();
        assert!(st.action("token", &ctx, &req, false).is_ok());
        req.action = "terminal_stop".into();
        req.terminal_id = Some(restored[0]["terminalId"].as_str().unwrap().into());
        st.action("token", &ctx, &req, false).unwrap();
        assert_eq!(list(&mut st), restored);
        st.owner("pty", "main")
            .unwrap()
            .update("revoke".into(), None, None)
            .unwrap();
        assert_eq!(list(&mut st), json!([restored[1]]));
    }

    #[test]
    fn history_survives_reconnect_but_is_isolated_and_bounded() {
        let owner = uuid();
        let chat = uuid();
        let other = uuid();
        let mut profile = JumpProfile {
            host: "gateway.test".into(),
            user: "alice".into(),
            port: 2222,
            legacy_host_key: false,
            key_path: None,
            ssh_alias: None,
        };
        let open = |chat: &str, profile: &JumpProfile| {
            let sid = uuid();
            register(&sid, owner.clone(), chat.to_string(), profile);
            let history = STATE.lock().terminals[&sid].history.clone();
            close(&sid);
            history
        };
        let first = uuid();
        register(&first, owner.clone(), chat.clone(), &profile);
        let history = STATE.lock().terminals[&first].history.clone();
        history.push(json!({"n":-1}));
        let second = open(&chat, &profile);
        assert!(second.0.lock().is_empty());
        second.push(json!({"n":-2}));
        assert_eq!(history.0.lock().len(), 1);
        close(&first);
        for i in 0..105 {
            history.push(json!({"n":i}));
        }
        let again = open(&chat, &profile);
        assert_eq!(again.0.lock().len(), 100);
        assert_eq!(again.0.lock()[0]["n"], 5);
        assert!(open(&other, &profile).0.lock().is_empty());
        profile.user = "bob".into();
        assert!(open(&chat, &profile).0.lock().is_empty());
        STATE
            .lock()
            .histories
            .retain(|(window, _, _), _| window != &owner);
    }

    #[test]
    fn relaxed_mode_only_sends_known_queries_and_tracks_each_decision() {
        for (mode, line, automatic) in [
            ("confirm", "pwd", false),
            ("relaxed", "ls -la /opt", true),
            ("relaxed", "rm example.txt", false),
            ("relaxed", "date -s now", false),
            ("relaxed", "pwd && whoami", false),
            ("relaxed", "echo TOKEN=dummy", false),
        ] {
            let (mut st, ctx, mut req) = setup(mode);
            req.command = Some(line.into());
            let status = st.action("token", &ctx, &req, false).unwrap().unwrap();
            assert_eq!(status["automatic"], automatic);
            assert!(status.get("history").is_none());
            let t = st.owner("pty", "main").unwrap();
            let pending = t.snapshot()["grant"]["pending"].clone();
            let id = pending["id"].as_str().unwrap();
            assert_eq!(pending["automatic"], automatic);
            let result = t.decide("chat", id, "auto");
            if automatic {
                assert_eq!(result.unwrap().unwrap(), format!("{line}\r"));
                assert!(t.decide("chat", id, "auto").is_err());
                t.history.finish(id, "sent", true);
            } else {
                assert!(result.is_err());
                assert!(t.decide("chat", id, "reject").unwrap().is_none());
            }
            let rows = t.history.0.lock();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["kind"], if automatic { "sent" } else { "reject" });
            assert_eq!(rows[0]["automatic"], automatic);
            assert_eq!(rows[0]["asset"], "demo");
            if line.contains("TOKEN") {
                assert!(rows[0]["command"].is_null());
            } else {
                assert_eq!(rows[0]["command"], line);
            }
        }
    }

    #[test]
    fn uncertain_prompt_or_paused_session_cannot_auto_send() {
        let (mut st, ctx, mut req) = setup("relaxed");
        req.command = Some("pwd".into());
        let t = st.owner("pty", "main").unwrap();
        t.observe("Continue [y/N]? ");
        req.cursor = Some(1);
        let status = st.action("token", &ctx, &req, false).unwrap().unwrap();
        assert_eq!(status["automatic"], false);
        let t = st.owner("pty", "main").unwrap();
        t.observe("\r\n[test@host ~]$ ");
        assert_eq!(t.history.0.lock()[0]["kind"], "cancelled");
        req.cursor = Some(t.grant.as_ref().unwrap().cursor);
        let status = st.action("token", &ctx, &req, false).unwrap().unwrap();
        assert_eq!(status["automatic"], true);
        let t = st.owner("pty", "main").unwrap();
        let id = t.snapshot()["grant"]["pending"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        t.pause();
        assert!(t.decide("chat", &id, "auto").is_err());
        assert_eq!(t.history.0.lock()[1]["kind"], "cancelled");
    }
}
