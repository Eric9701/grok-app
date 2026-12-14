//! WeCom proactive notifications: known chats, rules, rate limit, and dispatch.
//!
//! Event sends and MCP sends share [`super::channels::wecom::send_proactive`].
//! A failed notification is logged and never blocks the agent reply.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::channels::wecom;
use super::config;
use super::i18n;
use super::session::SessionStore;

pub const MARKDOWN_MAX_BYTES: usize = 20_480;
pub const PER_MINUTE: usize = 30;
pub const PER_HOUR: usize = 1_000;

const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 3_600_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotifyTarget {
    pub chat_id: String,
    #[serde(default = "default_p2p")]
    pub chat_type: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub selected: bool,
}

fn default_p2p() -> String {
    "p2p".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotifyEvents {
    #[serde(default)]
    pub completed: bool,
    #[serde(default = "default_true")]
    pub failed: bool,
    #[serde(default = "default_true")]
    pub approval: bool,
}

fn default_true() -> bool {
    true
}

impl Default for NotifyEvents {
    fn default() -> Self {
        Self {
            completed: false,
            failed: true,
            approval: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotifyRules {
    #[serde(default)]
    pub events: NotifyEvents,
    #[serde(default)]
    pub mcp_enabled: bool,
    #[serde(default)]
    pub targets: Vec<NotifyTarget>,
}

impl Default for NotifyRules {
    fn default() -> Self {
        Self {
            events: NotifyEvents::default(),
            mcp_enabled: false,
            targets: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct KnownSession {
    chat_id: String,
    #[serde(default = "default_p2p")]
    chat_type: String,
    #[serde(default)]
    sender_id: String,
    last_active_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SessionsFile {
    #[serde(default)]
    instances: HashMap<String, Vec<KnownSession>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ListedSession {
    pub chat_id: String,
    pub chat_type: String,
    pub sender_id: String,
    pub alias: String,
    pub selected: bool,
    pub last_active_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SendOutcome {
    pub chat_id: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub reach: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SendSource {
    Event,
    Test,
    Mcp,
    Compose,
}

impl SendSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Test => "test",
            Self::Mcp => "mcp",
            Self::Compose => "compose",
        }
    }
}

#[derive(Clone, Debug)]
struct AuditRow {
    at_ms: u64,
    target: String,
    source: &'static str,
    ok: bool,
    error: String,
}

#[derive(Default)]
struct ChatWindow {
    minute: VecDeque<u64>,
    hour: VecDeque<u64>,
}

impl ChatWindow {
    fn prune(&mut self, now: u64) {
        let minute_cut = now.saturating_sub(MINUTE_MS);
        let hour_cut = now.saturating_sub(HOUR_MS);
        while self.minute.front().is_some_and(|t| *t <= minute_cut) {
            self.minute.pop_front();
        }
        while self.hour.front().is_some_and(|t| *t <= hour_cut) {
            self.hour.pop_front();
        }
    }

    fn proactive_allowed(&mut self, now: u64) -> bool {
        self.prune(now);
        if self.minute.len() >= PER_MINUTE || self.hour.len() >= PER_HOUR {
            return false;
        }
        self.minute.push_back(now);
        self.hour.push_back(now);
        true
    }

    fn record_reply(&mut self, now: u64) {
        self.prune(now);
        self.minute.push_back(now);
        self.hour.push_back(now);
    }
}

struct LimitState {
    windows: HashMap<String, ChatWindow>,
    audits: HashMap<String, VecDeque<AuditRow>>,
    last_error: HashMap<String, String>,
}

impl LimitState {
    fn window_mut(&mut self, key: &str) -> &mut ChatWindow {
        self.windows.entry(key.to_string()).or_default()
    }
}

static LIMITS: LazyLock<Mutex<LimitState>> = LazyLock::new(|| {
    Mutex::new(LimitState {
        windows: HashMap::new(),
        audits: HashMap::new(),
        last_error: HashMap::new(),
    })
});

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn window_key(instance_id: &str, chat_id: &str) -> String {
    format!("{instance_id}\u{0}{chat_id}")
}

fn with_limits<T>(f: impl FnOnce(&mut LimitState) -> T) -> T {
    let mut guard = LIMITS.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut guard)
}

pub fn proactive_block_reason(mode: &str) -> Option<&'static str> {
    if mode.trim().eq_ignore_ascii_case("webhook") {
        Some("wecom: proactive push is only supported on the WebSocket long connection")
    } else {
        None
    }
}

pub fn truncate_markdown(input: &str) -> String {
    if input.len() <= MARKDOWN_MAX_BYTES {
        return input.to_string();
    }
    let budget = MARKDOWN_MAX_BYTES.saturating_sub(3);
    let mut end = budget.min(input.len());
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = input[..end].to_string();
    out.push('…');
    out
}

pub fn rules_from_options(options: &Value) -> NotifyRules {
    options
        .get("notify")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn sessions_path() -> PathBuf {
    crate::paths::app_data_root()
        .join("remote")
        .join("notify-sessions.json")
}

static SESSIONS_IO: Mutex<()> = Mutex::new(());

fn load_sessions(path: &Path) -> SessionsFile {
    let Ok(raw) = fs::read_to_string(path) else {
        return SessionsFile::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_sessions(path: &Path, file: &SessionsFile) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string_pretty(file) {
        let _ = fs::write(path, raw);
    }
}

pub fn record_seen(instance_id: &str, chat_id: &str, chat_type: &str, sender_id: &str) {
    record_seen_in(&sessions_path(), instance_id, chat_id, chat_type, sender_id);
}

fn record_seen_in(path: &Path, instance_id: &str, chat_id: &str, chat_type: &str, sender_id: &str) {
    let instance_id = instance_id.trim();
    let chat_id = chat_id.trim();
    if instance_id.is_empty() || chat_id.is_empty() {
        return;
    }
    let _io = SESSIONS_IO.lock().unwrap_or_else(|p| p.into_inner());
    let chat_type = if chat_type == "group" { "group" } else { "p2p" };
    let mut file = load_sessions(path);
    let rows = file.instances.entry(instance_id.to_string()).or_default();
    if let Some(row) = rows.iter_mut().find(|row| row.chat_id == chat_id) {
        row.chat_type = chat_type.to_string();
        if !sender_id.is_empty() {
            row.sender_id = sender_id.to_string();
        }
        row.last_active_ms = now_ms();
    } else {
        rows.push(KnownSession {
            chat_id: chat_id.to_string(),
            chat_type: chat_type.to_string(),
            sender_id: sender_id.to_string(),
            last_active_ms: now_ms(),
        });
        if rows.len() > 200 {
            rows.remove(0);
        }
    }
    save_sessions(path, &file);
}

pub fn forget_session(instance_id: &str, chat_id: &str) {
    forget_session_in(&sessions_path(), instance_id, chat_id);
}

fn forget_session_in(path: &Path, instance_id: &str, chat_id: &str) {
    let _io = SESSIONS_IO.lock().unwrap_or_else(|p| p.into_inner());
    let mut file = load_sessions(path);
    if let Some(rows) = file.instances.get_mut(instance_id) {
        rows.retain(|row| row.chat_id != chat_id);
    }
    save_sessions(path, &file);
}

pub fn list_sessions(instance_id: &str) -> Vec<ListedSession> {
    let options = config::list_instances()
        .into_iter()
        .find(|row| row.id == instance_id)
        .map(|row| row.options)
        .unwrap_or(Value::Null);
    list_sessions_in(&sessions_path(), instance_id, &options)
}

fn list_sessions_in(path: &Path, instance_id: &str, options: &Value) -> Vec<ListedSession> {
    let _io = SESSIONS_IO.lock().unwrap_or_else(|p| p.into_inner());
    let rules = rules_from_options(options);
    let file = load_sessions(path);
    let known = file.instances.get(instance_id).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for row in &known {
        let saved = rules.targets.iter().find(|t| t.chat_id == row.chat_id);
        out.push(ListedSession {
            chat_id: row.chat_id.clone(),
            chat_type: row.chat_type.clone(),
            sender_id: row.sender_id.clone(),
            alias: saved.map(|t| t.alias.clone()).unwrap_or_default(),
            selected: saved.is_some_and(|t| t.selected),
            last_active_ms: row.last_active_ms,
        });
    }
    for target in &rules.targets {
        if target.chat_id.trim().is_empty() {
            continue;
        }
        if out.iter().any(|row| row.chat_id == target.chat_id) {
            continue;
        }
        out.push(ListedSession {
            chat_id: target.chat_id.clone(),
            chat_type: if target.chat_type == "group" {
                "group".into()
            } else {
                "p2p".into()
            },
            sender_id: String::new(),
            alias: target.alias.clone(),
            selected: target.selected,
            last_active_ms: 0,
        });
    }
    out
}

/// Count an agent reply toward the shared per-chat quota. Replies still send.
pub fn record_reply(instance_id: &str, chat_id: &str) {
    if instance_id.is_empty() || chat_id.is_empty() {
        return;
    }
    let key = window_key(instance_id, chat_id);
    let now = now_ms();
    with_limits(|state| {
        state.window_mut(&key).record_reply(now);
    });
}

fn try_charge(instance_id: &str, chat_id: &str) -> bool {
    let key = window_key(instance_id, chat_id);
    let now = now_ms();
    with_limits(|state| state.window_mut(&key).proactive_allowed(now))
}

fn note_audit(instance_id: &str, target: &str, source: SendSource, result: &Result<(), String>) {
    let row = AuditRow {
        at_ms: now_ms(),
        target: target.to_string(),
        source: source.as_str(),
        ok: result.is_ok(),
        error: result.as_ref().err().cloned().unwrap_or_default(),
    };
    with_limits(|state| {
        if let Err(err) = result {
            state
                .last_error
                .insert(instance_id.to_string(), err.clone());
        }
        let rows = state.audits.entry(instance_id.to_string()).or_default();
        rows.push_back(row);
        while rows.len() > 8 {
            rows.pop_front();
        }
    });
    match result {
        Ok(()) => {
            tracing::info!(instance = %instance_id, target, source = source.as_str(), "wecom notify: sent")
        }
        Err(err) => {
            tracing::warn!(instance = %instance_id, target, source = source.as_str(), %err, "wecom notify: failed")
        }
    }
}

pub fn doctor_for(instance_id: &str) -> Value {
    let now = now_ms();
    let (minute, hour, last_error, recent) = with_limits(|state| {
        let mut minute = 0usize;
        let mut hour = 0usize;
        let prefix = format!("{instance_id}\u{0}");
        for (key, window) in state.windows.iter_mut() {
            if !key.starts_with(&prefix) {
                continue;
            }
            window.prune(now);
            minute = minute.max(window.minute.len());
            hour = hour.max(window.hour.len());
        }
        let last = state.last_error.get(instance_id).cloned();
        let recent = state
            .audits
            .get(instance_id)
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        json!({
                            "atMs": row.at_ms,
                            "target": row.target,
                            "source": row.source,
                            "ok": row.ok,
                            "error": row.error,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        (minute, hour, last, recent)
    });
    json!({
        "lastError": last_error,
        "minuteUsed": minute,
        "minuteLimit": PER_MINUTE,
        "hourUsed": hour,
        "hourLimit": PER_HOUR,
        "recent": recent,
    })
}

pub fn doctor_map() -> Value {
    let mut map = serde_json::Map::new();
    for inst in config::list_instances() {
        if inst.channel == "wecom" {
            map.insert(inst.id.clone(), doctor_for(&inst.id));
        }
    }
    Value::Object(map)
}

fn instance_mode(options: &Value) -> String {
    options
        .get("connect_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("websocket")
        .to_string()
}

fn zh_copy() -> bool {
    i18n::resolve_engine_lang().starts_with("zh")
}

fn event_markdown(kind: &str, summary: &str) -> String {
    let summary = summary.trim();
    let body = if zh_copy() {
        match kind {
            "failed" => format!("**任务失败**\n{summary}"),
            "approval" => format!("**需要人工介入**\n{summary}"),
            _ => format!("**任务完成**\n{summary}"),
        }
    } else {
        match kind {
            "failed" => format!("**Task failed**\n{summary}"),
            "approval" => format!("**Needs a person**\n{summary}"),
            _ => format!("**Task finished**\n{summary}"),
        }
    };
    truncate_markdown(&body)
}

fn test_markdown() -> String {
    if zh_copy() {
        "**测试**\nAtlas 可以向此会话主动发送通知。".into()
    } else {
        "**Test**\nAtlas can send a proactive notification to this chat.".into()
    }
}

fn outcome_from(chat_id: &str, result: Result<(), String>) -> SendOutcome {
    match result {
        Ok(()) => SendOutcome {
            chat_id: chat_id.to_string(),
            ok: true,
            error: None,
            reach: false,
        },
        Err(err) => {
            let reach = err.contains("wecom: reach:");
            SendOutcome {
                chat_id: chat_id.to_string(),
                ok: false,
                error: Some(err),
                reach,
            }
        }
    }
}

async fn send_one(
    instance_id: &str,
    target: &NotifyTarget,
    markdown: &str,
    source: SendSource,
) -> SendOutcome {
    let chat_id = target.chat_id.trim();
    if chat_id.is_empty() {
        let err = "wecom: missing chat id".to_string();
        note_audit(instance_id, chat_id, source, &Err(err.clone()));
        return outcome_from(chat_id, Err(err));
    }
    if !try_charge(instance_id, chat_id) {
        let err = "wecom: rate limit".to_string();
        note_audit(instance_id, chat_id, source, &Err(err.clone()));
        return outcome_from(chat_id, Err(err));
    }
    let result = wecom::send_proactive(instance_id, chat_id, &target.chat_type, markdown).await;
    note_audit(instance_id, chat_id, source, &result);
    outcome_from(chat_id, result)
}

fn ensure_live(instance_id: &str) -> Result<(), String> {
    if wecom::ws_is_live(instance_id) {
        Ok(())
    } else {
        Err("wecom ws: long connection is not authenticated".into())
    }
}

pub async fn send_compose(
    instance_id: &str,
    chat_id: &str,
    chat_type: &str,
    text: &str,
    files: &[String],
) -> Result<SendOutcome, String> {
    let inst = config::list_instances()
        .into_iter()
        .find(|row| row.id == instance_id && row.channel == "wecom")
        .ok_or_else(|| "wecom: instance not found".to_string())?;
    if let Some(reason) = proactive_block_reason(&instance_mode(&inst.options)) {
        return Err(reason.to_string());
    }
    ensure_live(instance_id)?;
    let chat_id = chat_id.trim();
    if chat_id.is_empty() {
        return Err("wecom: missing chat id".into());
    }
    if files.len() > 5 {
        return Err("wecom file: too many".into());
    }
    let markdown = truncate_markdown(text.trim());
    if markdown.is_empty() && files.is_empty() {
        return Err("wecom: empty message".into());
    }
    let target = NotifyTarget {
        chat_id: chat_id.to_string(),
        chat_type: if chat_type == "group" { "group" } else { "p2p" }.to_string(),
        alias: String::new(),
        selected: true,
    };
    if !markdown.is_empty() {
        let outcome = send_one(instance_id, &target, &markdown, SendSource::Compose).await;
        if !outcome.ok {
            return Ok(outcome);
        }
    }
    for path in files {
        if !try_charge(instance_id, chat_id) {
            let err = "wecom: rate limit".to_string();
            note_audit(instance_id, chat_id, SendSource::Compose, &Err(err.clone()));
            return Ok(outcome_from(chat_id, Err(err)));
        }
        let result = wecom::send_proactive_file(
            instance_id,
            chat_id,
            &target.chat_type,
            std::path::Path::new(path),
        )
        .await;
        note_audit(instance_id, chat_id, SendSource::Compose, &result);
        if result.is_err() {
            return Ok(outcome_from(chat_id, result));
        }
    }
    Ok(outcome_from(chat_id, Ok(())))
}

pub async fn send_test(
    instance_id: &str,
    targets: &[NotifyTarget],
) -> Result<Vec<SendOutcome>, String> {
    let inst = config::list_instances()
        .into_iter()
        .find(|row| row.id == instance_id && row.channel == "wecom")
        .ok_or_else(|| "wecom: instance not found".to_string())?;
    if let Some(reason) = proactive_block_reason(&instance_mode(&inst.options)) {
        return Err(reason.to_string());
    }
    ensure_live(instance_id)?;
    let markdown = test_markdown();
    let mut out = Vec::new();
    for target in targets {
        out.push(send_one(instance_id, target, &markdown, SendSource::Test).await);
    }
    if out.is_empty() {
        return Err("wecom: no notify target selected".into());
    }
    Ok(out)
}

pub async fn dispatch_turn(instance_id: &str, kind: &str, summary: &str) {
    let Some(inst) = config::list_instances()
        .into_iter()
        .find(|row| row.id == instance_id && row.channel == "wecom")
    else {
        return;
    };
    if proactive_block_reason(&instance_mode(&inst.options)).is_some() {
        return;
    }
    let rules = rules_from_options(&inst.options);
    let enabled = match kind {
        "failed" => rules.events.failed,
        "approval" => rules.events.approval,
        _ => rules.events.completed,
    };
    if !enabled {
        return;
    }
    let targets: Vec<NotifyTarget> = rules.targets.into_iter().filter(|t| t.selected).collect();
    if targets.is_empty() {
        return;
    }
    if ensure_live(instance_id).is_err() {
        let err = "wecom ws: long connection is not authenticated".to_string();
        note_audit(instance_id, "*", SendSource::Event, &Err(err));
        return;
    }
    let markdown = event_markdown(kind, summary);
    for target in targets {
        let _ = send_one(instance_id, &target, &markdown, SendSource::Event).await;
    }
}

pub fn on_approval_pending(session_id: &str, tool: &str, title: &str) {
    let session_id = session_id.to_string();
    let tool = tool.to_string();
    let title = title.to_string();
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    handle.spawn(async move {
        let summary = if zh_copy() {
            format!("{tool}：{title}\n请回到应用或在会话里处理。")
        } else {
            format!("{tool}: {title}\nOpen the app or reply in this chat to continue.")
        };
        let mut seen = Vec::new();
        for (scope, _) in SessionStore::bindings_for_session(&session_id) {
            let Some((channel, instance_id)) = parse_scope(&scope) else {
                continue;
            };
            if channel != "wecom" || seen.iter().any(|id: &String| id == instance_id) {
                continue;
            }
            seen.push(instance_id.to_string());
            dispatch_turn(instance_id, "approval", &summary).await;
        }
    });
}

fn parse_scope(scope: &str) -> Option<(&str, &str)> {
    let mut parts = scope.splitn(4, ':');
    let channel = parts.next()?;
    let instance = parts.next()?;
    if channel.is_empty() || instance.is_empty() {
        return None;
    }
    Some((channel, instance))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetResolve {
    One(NotifyTarget),
    Candidates(Vec<NotifyTarget>),
}

pub fn resolve_target(targets: &[NotifyTarget], query: &str) -> TargetResolve {
    let query = query.trim();
    if query.is_empty() {
        return TargetResolve::Candidates(targets.to_vec());
    }
    let alias_hits: Vec<NotifyTarget> = targets
        .iter()
        .filter(|t| !t.alias.trim().is_empty() && t.alias.trim() == query)
        .cloned()
        .collect();
    if alias_hits.len() == 1 {
        return TargetResolve::One(alias_hits[0].clone());
    }
    if alias_hits.len() > 1 {
        return TargetResolve::Candidates(alias_hits);
    }
    let id_hits: Vec<NotifyTarget> = targets
        .iter()
        .filter(|t| t.chat_id == query)
        .cloned()
        .collect();
    if id_hits.len() == 1 {
        return TargetResolve::One(id_hits[0].clone());
    }
    if id_hits.len() > 1 {
        return TargetResolve::Candidates(id_hits);
    }
    TargetResolve::Candidates(targets.to_vec())
}

struct WecomInst {
    id: String,
    name: String,
    options: Value,
}

fn wecom_instances() -> Vec<WecomInst> {
    config::list_instances()
        .into_iter()
        .filter(|row| row.channel == "wecom")
        .map(|row| WecomInst {
            id: row.id,
            name: row.name,
            options: row.options,
        })
        .collect()
}

fn mcp_candidates(rows: &[WecomInst]) -> Vec<&WecomInst> {
    rows.iter()
        .filter(|row| {
            proactive_block_reason(&instance_mode(&row.options)).is_none()
                && rules_from_options(&row.options).mcp_enabled
        })
        .collect()
}

pub fn any_mcp_enabled() -> bool {
    !mcp_candidates(&wecom_instances()).is_empty()
}

fn pick_default<'a>(rows: &'a [WecomInst]) -> Result<&'a WecomInst, Value> {
    let candidates = mcp_candidates(rows);
    if candidates.is_empty() {
        return Err(json!({
            "ok": false,
            "code": "not_enabled",
            "message": "No WeCom long-connection bot has MCP send enabled.",
        }));
    }
    if candidates.len() == 1 {
        return Ok(candidates[0]);
    }
    let named: Vec<&&WecomInst> = candidates
        .iter()
        .filter(|row| row.name.trim() == "default")
        .collect();
    if named.len() == 1 {
        return Ok(named[0]);
    }
    Err(ambiguous(&candidates))
}

fn ambiguous(rows: &[&WecomInst]) -> Value {
    json!({
        "ok": false,
        "code": "ambiguous",
        "message": "Name the bot instance. More than one WeCom bot can send.",
        "candidates": rows.iter().map(|row| json!({
            "id": row.id,
            "name": row.name,
        })).collect::<Vec<_>>(),
    })
}

fn find_channel<'a>(rows: &'a [WecomInst], channel: &str) -> Result<&'a WecomInst, Value> {
    let channel = channel.trim();
    if channel.is_empty() || channel == "default" {
        return pick_default(rows);
    }
    let hits: Vec<&WecomInst> = rows
        .iter()
        .filter(|row| row.id == channel || row.name == channel)
        .filter(|row| proactive_block_reason(&instance_mode(&row.options)).is_none())
        .collect();
    if hits.len() == 1 {
        let rules = rules_from_options(&hits[0].options);
        if !rules.mcp_enabled {
            return Err(json!({
                "ok": false,
                "code": "not_enabled",
                "message": "MCP send is off for this bot. Turn it on in Settings, then save.",
            }));
        }
        return Ok(hits[0]);
    }
    if hits.is_empty() {
        return Err(json!({
            "ok": false,
            "code": "not_found",
            "message": "No WeCom long-connection bot matches that name.",
        }));
    }
    Err(ambiguous(&hits))
}

fn target_view(row: &ListedSession) -> Value {
    json!({
        "alias": row.alias,
        "chatId": row.chat_id,
        "chatType": row.chat_type,
        "lastActiveMs": row.last_active_ms,
    })
}

pub fn http_channels() -> Value {
    let channels: Vec<Value> = wecom_instances()
        .iter()
        .map(|row| {
            let mode = instance_mode(&row.options);
            let proactive = proactive_block_reason(&mode).is_none();
            json!({
                "id": row.id,
                "name": row.name,
                "channel": "wecom",
                "connected": wecom::ws_is_live(&row.id),
                "mcpEnabled": rules_from_options(&row.options).mcp_enabled,
                "proactive": proactive,
                "msgtypes": ["markdown"],
            })
        })
        .collect();
    json!({ "channels": channels })
}

pub fn http_targets(channel: Option<&str>) -> Value {
    let rows = wecom_instances();
    let picked = match channel.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => find_channel(&rows, name),
        None => pick_default(&rows),
    };
    let inst = match picked {
        Ok(inst) => inst,
        Err(err) => return err,
    };
    let targets = list_sessions(&inst.id);
    json!({
        "ok": true,
        "instanceId": inst.id,
        "name": inst.name,
        "targets": targets.iter().map(target_view).collect::<Vec<_>>(),
    })
}

pub async fn http_send(channel: Option<&str>, target: &str, text: &str) -> Value {
    let text = text.trim();
    if text.is_empty() {
        return json!({
            "ok": false,
            "code": "missing_text",
            "message": "text is required",
        });
    }
    let rows = wecom_instances();
    let picked = match channel.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => find_channel(&rows, name),
        None => pick_default(&rows),
    };
    let (instance_id, name, options) = match picked {
        Ok(row) => (row.id.clone(), row.name.clone(), row.options.clone()),
        Err(err) => return err,
    };
    let listed = list_sessions(&instance_id);
    let catalog: Vec<NotifyTarget> = listed
        .iter()
        .map(|row| NotifyTarget {
            chat_id: row.chat_id.clone(),
            chat_type: row.chat_type.clone(),
            alias: row.alias.clone(),
            selected: true,
        })
        .collect();
    let resolved = resolve_target(&catalog, target);
    let chosen = match resolved {
        TargetResolve::One(target) => target,
        TargetResolve::Candidates(cands) => {
            return json!({
                "ok": false,
                "code": "ambiguous",
                "message": "That note or chat id is missing or not unique. Ask which target, and do not guess. Personal WeChat is not connected.",
                "candidates": cands.iter().map(|row| json!({
                    "alias": row.alias,
                    "chatId": row.chat_id,
                    "chatType": row.chat_type,
                })).collect::<Vec<_>>(),
            });
        }
    };
    if proactive_block_reason(&instance_mode(&options)).is_some() {
        return json!({
            "ok": false,
            "code": "unsupported",
            "message": "Proactive push is only supported on the WeCom WebSocket long connection.",
        });
    }
    if let Err(err) = ensure_live(&instance_id) {
        return json!({
            "ok": false,
            "code": "not_connected",
            "message": err,
        });
    }
    let markdown = truncate_markdown(text);
    let outcome = send_one(&instance_id, &chosen, &markdown, SendSource::Mcp).await;
    let ok = outcome.ok;
    let reach = outcome.reach;
    json!({
        "ok": ok,
        "code": if ok { "sent" } else if reach { "reach" } else { "send_failed" },
        "instanceId": instance_id,
        "name": name,
        "results": [outcome],
        "message": if reach {
            "The person or group must message the bot once before a proactive send can arrive."
        } else {
            ""
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_mode_rejects_proactive_push() {
        assert!(proactive_block_reason("webhook").is_some());
        assert!(proactive_block_reason("Webhook").is_some());
        assert!(proactive_block_reason("websocket").is_none());
        assert!(proactive_block_reason("").is_none());
    }

    #[test]
    fn markdown_truncates_on_a_char_boundary() {
        let input = "你".repeat(10_000);
        assert!(input.len() > MARKDOWN_MAX_BYTES);
        let out = truncate_markdown(&input);
        assert!(out.len() <= MARKDOWN_MAX_BYTES);
        assert!(out.ends_with('…'));
        assert!(out.is_char_boundary(out.len()));
    }

    #[test]
    fn missing_rules_default_failure_and_approval_on() {
        let rules = rules_from_options(&json!({}));
        assert!(!rules.events.completed);
        assert!(rules.events.failed);
        assert!(rules.events.approval);
        assert!(!rules.mcp_enabled);
        let partial = rules_from_options(&json!({
            "notify": { "events": { "completed": true, "failed": false } }
        }));
        assert!(partial.events.completed);
        assert!(!partial.events.failed);
        assert!(partial.events.approval);
    }

    #[test]
    fn alias_match_is_exact_and_does_not_guess() {
        let targets = vec![
            NotifyTarget {
                chat_id: "u-zhang".into(),
                chat_type: "p2p".into(),
                alias: "张三".into(),
                selected: true,
            },
            NotifyTarget {
                chat_id: "u-li".into(),
                chat_type: "p2p".into(),
                alias: "李四".into(),
                selected: true,
            },
        ];
        match resolve_target(&targets, "张三") {
            TargetResolve::One(hit) => assert_eq!(hit.chat_id, "u-zhang"),
            other => panic!("expected one, got {other:?}"),
        }
        match resolve_target(&targets, "u-li") {
            TargetResolve::One(hit) => assert_eq!(hit.alias, "李四"),
            other => panic!("expected id match, got {other:?}"),
        }
        match resolve_target(&targets, "王五") {
            TargetResolve::Candidates(cands) => assert_eq!(cands.len(), 2),
            TargetResolve::One(_) => panic!("must not guess"),
        }
    }

    #[test]
    fn duplicate_alias_returns_candidates() {
        let targets = vec![
            NotifyTarget {
                chat_id: "a".into(),
                chat_type: "p2p".into(),
                alias: "张三".into(),
                selected: true,
            },
            NotifyTarget {
                chat_id: "b".into(),
                chat_type: "group".into(),
                alias: "张三".into(),
                selected: true,
            },
        ];
        match resolve_target(&targets, "张三") {
            TargetResolve::Candidates(cands) => assert_eq!(cands.len(), 2),
            TargetResolve::One(_) => panic!("ambiguous alias"),
        }
    }

    #[test]
    fn token_bucket_refuses_the_31st_send_in_a_minute() {
        let mut window = ChatWindow::default();
        let start = 1_000_000u64;
        for _ in 0..PER_MINUTE {
            assert!(window.proactive_allowed(start));
        }
        assert!(!window.proactive_allowed(start + 1));
        assert!(window.proactive_allowed(start + MINUTE_MS + 1));
    }

    #[test]
    fn replies_consume_the_same_minute_window() {
        let mut window = ChatWindow::default();
        let start = 5_000u64;
        for _ in 0..PER_MINUTE {
            window.record_reply(start);
        }
        assert!(!window.proactive_allowed(start + 10));
    }

    #[test]
    fn known_session_roundtrip_keeps_the_raw_id() {
        let path = std::env::temp_dir().join(format!(
            "grok-notify-sessions-{}-{}.json",
            std::process::id(),
            now_ms()
        ));
        let _ = fs::remove_file(&path);
        record_seen_in(&path, "inst", "userid-opaque", "p2p", "userid-opaque");
        record_seen_in(&path, "inst", "userid-opaque", "p2p", "userid-opaque");
        let listed = list_sessions_in(
            &path,
            "inst",
            &json!({
                "notify": {
                    "targets": [{
                        "chatId": "userid-opaque",
                        "chatType": "p2p",
                        "alias": "张三",
                        "selected": true
                    }]
                }
            }),
        );
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].chat_id, "userid-opaque");
        assert_eq!(listed[0].alias, "张三");
        assert!(listed[0].selected);
        forget_session_in(&path, "inst", "userid-opaque");
        let gone = list_sessions_in(&path, "inst", &json!({}));
        assert!(gone.is_empty());
        let _ = fs::remove_file(&path);
    }
}
