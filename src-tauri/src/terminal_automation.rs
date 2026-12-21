//! SSH and JumpServer share an interactive, human-owned PTY. The MCP has no write primitive.
//! The foreground UI consumes a current proposal once. Only queries meeting
//! the host's relaxed policy can bypass the per-command confirmation dialog.
#[path = "terminal_policy.rs"]
mod policy;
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
    collections::HashMap,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

#[derive(Deserialize)]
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
struct Terminal {
    owner: String,
    chat: String,
    view_seq: u64,
    grant: Option<Grant>,
    history: History,
}
struct Grant {
    id: String,
    project: String,
    paused: bool,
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
        if let Some(g) = self.grant.as_mut().filter(|g| !g.paused) {
            self.history.cancel(g, "cancelled");
            g.paused = true;
            g.id = uuid();
            g.cancel("idle");
            g.output.clear();
        }
    }

    fn status(&mut self, project: Option<&str>) {
        self.expire();
        let Some(project) = project else {
            self.pause();
            return;
        };
        if let Some(g) = &mut self.grant {
            if g.project != project {
                self.clear();
                return;
            }
            if g.paused {
                g.output.clear();
                g.paused = false;
            }
            g.heartbeat = Instant::now();
        }
    }

    fn expire(&mut self) {
        if self
            .grant
            .as_ref()
            .is_some_and(|g| !g.paused && g.heartbeat.elapsed() > Duration::from_secs(6))
        {
            self.clear();
        }
        if let Some(g) = &mut self.grant {
            if g.pending
                .as_ref()
                .is_some_and(|p| p.created.elapsed() > Duration::from_secs(60))
            {
                self.history.cancel(g, "expired");
                g.cancel("expired");
            }
        }
    }
    fn observe(&mut self, data: &str) {
        self.expire();
        let Some(g) = &mut self.grant else { return };
        // Any new output invalidates the state the human was asked to approve.
        if g.pending.is_some() {
            self.history.cancel(g, "cancelled");
            g.cancel("changed");
        }
        g.cursor += 1;
        g.output.push_str(data);
        // Inspect the new bytes with overlap for prompts spanning reads. Avoid
        // repeatedly parsing the entire scrollback under the registry lock.
        let start = g.output.len().saturating_sub(data.len() + 512);
        let lower =
            output_plain(&g.output[g.output.floor_char_boundary(start)..]).to_ascii_lowercase();
        if [
            "password:",
            "password for ",
            "passphrase",
            "verification code",
            "one-time password",
            "密码",
            "验证码",
            "opt>",
            "[host]",
            "资产列表",
            "connection closed",
            "private key-----",
            "logout\n",
            "last login:",
            "multifactor authentication",
        ]
        .iter()
        .any(|v| lower.contains(v))
        {
            self.clear();
            return;
        }
        // The user attests to an empty shell at grant time. Once a command
        // has been sent, wait for a recognizable prompt before auto-sending.
        let prompt = lower.trim_end_matches(' ');
        g.query_ready = prompt.ends_with(['$', '#', '%', '❯']);
        if g.paused {
            // Keep only enough overlap for split menu/authentication prompts.
            // This tail is discarded on resume and never returned by MCP.
            let start = g
                .output
                .floor_char_boundary(g.output.len().saturating_sub(512));
            g.output.drain(..start);
            return;
        }
        const MAX: usize = 24576;
        if g.output.len() > MAX {
            // Never expose an orphaned suffix of a secret or escape sequence.
            let start = g.output.floor_char_boundary(g.output.len() - MAX);
            if let Some(i) = g.output[start..].find('\n') {
                let end = start + i + 1;
                g.output.drain(..end);
            } else {
                self.clear();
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
                !g.paused && g.chat == chat && matches!(g.mode.as_str(), "confirm" | "relaxed")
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
        let grant = self.grant.as_ref().filter(|g| !g.paused).map(|g| {
            json!({"chat":g.chat,"asset":g.asset,"mode":g.mode,
            "pending":g.pending.as_ref().map(|p|json!({"id":p.id,"command":p.line,"automatic":g.can_auto()}))})
        });
        json!({"grant":grant})
    }
}

impl Grant {
    fn can_auto(&self) -> bool {
        !self.paused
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
        json!({"terminalId":self.id,"asset":self.asset,"mode":self.mode,"cursor":self.cursor,"decision":self.decision,"automatic":self.can_auto()})
    }
    fn propose(&mut self, req: &Request) -> Result<(), String> {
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
    state.terminals.insert(
        sid.into(),
        Terminal {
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
        t.clear();
    }
}
pub fn observe(sid: &str, data: &str) {
    if let Some(t) = STATE.lock().terminals.get_mut(sid) {
        t.observe(data);
    }
}
pub fn takeover(sid: &str) {
    if let Some(t) = STATE.lock().terminals.get_mut(sid) {
        t.clear();
    }
}
impl State {
    fn pause(&mut self, chat: &str) {
        self.connections.remove(chat);
        for t in self.terminals.values_mut().filter(|t| t.chat == chat) {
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
            "read" | "confirm" | "relaxed" | "approve" | "auto"
        ) || (self.action == "status"
            && STATE.lock().terminals.get(&self.sid).is_some_and(|t| {
                t.grant
                    .as_ref()
                    .is_some_and(|g| g.paused || self.view_seq > t.view_seq)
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
                    } else {
                        t.clear();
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
    state
        .owner(&sid, owner)?
        .update(action, asset, valid.then_some(project))
}

impl Terminal {
    fn update(
        &mut self,
        action: String,
        asset: Option<String>,
        project: Option<&str>,
    ) -> Result<Value, String> {
        let t = self;
        t.expire();
        match action.as_str() {
            "revoke" => t.clear(),
            "pause" => t.pause(),
            "status" => t.status(project),
            "history" | "clearHistory" => {
                let mut rows = t.history.0.lock();
                if action == "clearHistory" {
                    rows.clear();
                }
                return Ok(json!({"history":*rows}));
            }
            "read" | "confirm" | "relaxed" => {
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
                t.clear();
                t.history.push(json!({"kind":action,"asset":asset}));
                t.grant = Some(Grant {
                    id: uuid(),
                    project: project.into(),
                    paused: false,
                    query_ready: true,
                    asset,
                    chat: t.chat.clone(),
                    mode: action,
                    cursor: 0,
                    output: String::new(),
                    heartbeat: Instant::now(),
                    pending: None,
                    decision: "idle",
                });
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
            let Some(g) = t.grant.as_mut().filter(|g| !g.paused && &g.chat == chat) else {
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
                    t.clear();
                    return Ok(Some(json!({"revoked":true})));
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
            paused: false,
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
    fn parked_chat_resumes_only_its_own_grant_with_fresh_id() {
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
        assert!(t.snapshot()["grant"].is_null());
        assert!(t.decide("chat", &old, "approve").is_err());
        req.action = "terminal_list".into();
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap().unwrap()["terminals"],
            json!([])
        );
        assert!(st.check_view("pty", "main", "different", 1).is_err());
        st.check_view("pty", "main", "chat", 3).unwrap();
        assert!(st.check_view("pty", "main", "chat", 2).is_err());
        let t = st.owner("pty", "main").unwrap();
        t.status(Some("project"));
        assert_eq!(t.snapshot()["grant"]["mode"], "confirm");
        assert!(t.decide("chat", &old, "approve").is_err());
        let id = t.grant.as_ref().unwrap().id.clone();
        assert_ne!(id, "grant");
        req.action = "terminal_read".into();
        assert!(st.action("token", &ctx, &req, false).is_err());
        req.terminal_id = Some(id);
        assert_eq!(
            st.action("token", &ctx, &req, false).unwrap().unwrap()["output"],
            ""
        );
    }

    #[test]
    fn pause_cannot_undo_takeover_or_reauthorize_after_a_menu_or_move() {
        for reason in ["manual", "menu", "move"] {
            let (mut st, _, _) = setup("read");
            st.pause("chat");
            let t = st.owner("pty", "main").unwrap();
            match reason {
                "manual" => t.clear(),
                "menu" => {
                    t.observe("Op");
                    t.observe("t> ");
                }
                _ => t.status(Some("different")),
            }
            t.status(Some("project"));
            assert!(t.grant.is_none());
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
        assert!(st.terminals["pty"].grant.as_ref().unwrap().paused);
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
                "input" => t.clear(),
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
            if matches!(cause, "input" | "heartbeat" | "menu" | "password") {
                assert!(t.grant.is_none());
            }
        }
    }

    #[test]
    fn focus_reports_preserve_grant_and_pending_but_keyboard_input_revokes() {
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
            assert!(STATE.lock().terminals.remove(&sid).unwrap().grant.is_none());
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
        assert_eq!(list(&mut st), json!([]));
        for sid in ["pty", "second"] {
            st.owner(sid, "main")
                .unwrap()
                .update("status".into(), None, Some("project"))
                .unwrap();
        }
        let restored = list(&mut st);
        assert_eq!(restored.as_array().unwrap().len(), 2);
        assert_ne!(restored[0]["terminalId"], a);
        assert_ne!(restored[1]["terminalId"], b);
        assert_eq!(restored[0]["decision"], "idle");
        req.action = "terminal_status".into();
        assert!(st.action("token", &ctx, &req, false).is_err());
        req.action = "terminal_stop".into();
        req.terminal_id = Some(restored[0]["terminalId"].as_str().unwrap().into());
        st.action("token", &ctx, &req, false).unwrap();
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
