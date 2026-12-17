//! In-memory grants, one serial queue per page, and the action pipeline.
//! The registry lock is never held across a page call or an approval wait.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use parking_lot::Mutex;
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;

use super::driver::{self, PageDriver};
use super::policy;
use super::types::*;

mod windows;
use windows::NativePopup;

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub struct Limits {
    pub read_ttl: Duration,
    pub interact_ttl: Duration,
    pub approval: Duration,
    pub slot_wait: Duration,
    pub max_waiters: usize,
    pub result_bytes: usize,
}

impl Limits {
    pub fn product() -> Self {
        Self {
            read_ttl: Duration::from_secs(policy::read_ttl_secs()),
            interact_ttl: Duration::from_secs(policy::read_ttl_secs()),
            approval: Duration::from_secs(30),
            slot_wait: Duration::from_secs(20),
            max_waiters: 4,
            result_bytes: 32 * 1024,
        }
    }

    pub fn test() -> Self {
        Self {
            read_ttl: Duration::from_secs(600),
            interact_ttl: Duration::from_secs(600),
            approval: Duration::from_millis(200),
            slot_wait: Duration::from_millis(300),
            max_waiters: 4,
            result_bytes: 32 * 1024,
        }
    }
}

struct Clock {
    start: Instant,
    extra_ms: AtomicU64,
}

impl Clock {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            extra_ms: AtomicU64::new(0),
        }
    }

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64 + self.extra_ms.load(Ordering::Relaxed)
    }

    fn advance(&self, ms: u64) {
        self.extra_ms.fetch_add(ms, Ordering::Relaxed);
    }
}

struct Connection {
    session_id: String,
    project_id: String,
    window_ms: u64,
    hits: u32,
}

struct View {
    view_id: String,
    window_label: String,
    tab_id: String,
    native_label: String,
    generation: u64,
    client_seq: u64,
    visible: bool,
    seq: u64,
    stuck: bool,
    timeouts: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Read,
    Interact,
    Trusted,
}

impl Level {
    fn mode(self) -> Mode {
        match self {
            Self::Read => Mode::ReadOnly,
            Self::Interact => Mode::Interactive,
            Self::Trusted => Mode::Trusted,
        }
    }
}

#[allow(dead_code)]
struct Grant {
    id: String,
    session_id: String,
    project_id: String,
    view_id: String,
    window_label: String,
    origin: String,
    level: Level,
    follow_popups: bool,
    follow_windows: bool,
    // A single handoff to a host-generated tab, valid only while this grant lives.
    pending_popup: Option<(String, u64)>,
    epoch: u64,
    // Only an explicit trusted grant lives for the lifetime of this binding.
    expires_at: Option<u64>,
    paused: bool,
    confirming: bool,
    title: String,
}

impl Grant {
    fn expired(&self, now: u64) -> bool {
        self.expires_at.is_some_and(|deadline| deadline <= now)
    }
}

#[derive(Clone)]
struct StoredEl {
    node_id: u64,
    refer: String,
    tag: String,
    role: String,
    name: String,
    nth: u32,
    match_count: u32,
    sensitive: bool,
    actionable: bool,
    requires_approval: bool,
    disabled: bool,
    required: bool,
    option_index: Option<u32>,
}

#[allow(dead_code)]
struct Snapshot {
    id: String,
    path: String,
    doc: String,
    elements: Vec<StoredEl>,
    next_offset: Option<u32>,
}

struct Slot {
    owner: Option<u64>,
    next_ticket: u64,
    waiters: VecDeque<(u64, Sender<u64>)>,
}

#[allow(dead_code)]
struct PendingApproval {
    enter_text: Option<String>,
    terminal: bool,
    sender: Sender<bool>,
    epoch: u64,
    generation: u64,
    snapshot_id: String,
    fingerprint: String,
    view_id: String,
    window_label: String,
    role: String,
    name: String,
    origin: String,
}

struct Memo {
    hash: String,
    body: ActionBody,
}

struct Inner {
    next: u64,
    connections: HashMap<String, Connection>,
    session_token: HashMap<String, String>,
    views: HashMap<String, View>,
    native: HashMap<String, NativePopup>,
    by_label: HashMap<String, String>,
    by_tab: HashMap<String, String>,
    grants: HashMap<String, Grant>,
    grant_by_session: HashMap<String, String>,
    grant_by_view: HashMap<String, String>,
    snapshots: HashMap<String, Snapshot>,
    slots: HashMap<String, Slot>,
    approvals: HashMap<String, PendingApproval>,
    events: HashMap<String, VecDeque<AutomationEvent>>,
    memos: HashMap<String, Memo>,
    memo_order: VecDeque<String>,
}

impl Inner {
    fn new() -> Self {
        Self {
            next: 0,
            connections: HashMap::new(),
            session_token: HashMap::new(),
            views: HashMap::new(),
            native: HashMap::new(),
            by_label: HashMap::new(),
            by_tab: HashMap::new(),
            grants: HashMap::new(),
            grant_by_session: HashMap::new(),
            grant_by_view: HashMap::new(),
            snapshots: HashMap::new(),
            slots: HashMap::new(),
            approvals: HashMap::new(),
            events: HashMap::new(),
            memos: HashMap::new(),
            memo_order: VecDeque::new(),
        }
    }

    fn nid(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }
}

pub struct Automation {
    inner: Mutex<Inner>,
    clock: Clock,
    limits: Limits,
    key: [u8; 32],
}

impl Automation {
    pub fn new(limits: Limits) -> Self {
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        Self {
            inner: Mutex::new(Inner::new()),
            clock: Clock::new(),
            limits,
            key,
        }
    }

    pub fn advance_clock(&self, ms: u64) {
        self.clock.advance(ms);
    }

    pub fn issue_connection(&self, session_id: &str, project_id: &str) -> String {
        let mut raw = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut raw);
        let token = hex::encode(raw);
        let mut guard = self.inner.lock();
        Self::drop_grant_for_session(&mut guard, session_id);
        if let Some(old) = guard
            .session_token
            .insert(session_id.to_string(), token.clone())
        {
            guard.connections.remove(&old);
        }
        guard.connections.insert(
            token.clone(),
            Connection {
                session_id: session_id.to_string(),
                project_id: project_id.to_string(),
                window_ms: self.clock.now_ms(),
                hits: 0,
            },
        );
        token
    }

    pub fn connection_session(&self, token: &str) -> Option<String> {
        self.inner
            .lock()
            .connections
            .get(token)
            .map(|c| c.session_id.clone())
    }

    pub fn release_page(&self, session_id: &str) {
        Self::drop_grant_for_session(&mut self.inner.lock(), session_id);
    }

    /// A native popup stays manual. Never bypass the cross-site prompt for
    /// an opener that is under automation, or reserve a child grant for it.
    pub fn allow_native_popup(&self, label: &str, origin: &str) -> bool {
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        guard
            .by_label
            .get(label)
            .and_then(|id| guard.grant_by_view.get(id))
            .and_then(|gid| guard.grants.get(gid))
            .is_none_or(|grant| grant.origin == origin)
    }

    /// Returns (confirm external navigation, request a single trust transfer).
    /// Uncontrolled tabs never manufacture a grant, even on the same origin.
    pub fn popup_request(&self, label: &str, origin: &str, tab: &str) -> (bool, bool) {
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        let Some(gid) = guard
            .by_label
            .get(label)
            .and_then(|id| guard.grant_by_view.get(id))
            .cloned()
        else {
            return (false, false);
        };
        let Some(grant) = guard.grants.get_mut(&gid) else {
            return (false, false);
        };
        let now = self.clock.now_ms();
        let external = grant.origin != origin;
        let follow = !external
            && grant.follow_popups
            && grant.level == Level::Trusted
            && !grant.paused
            && !grant.confirming
            && !grant
                .pending_popup
                .as_ref()
                .is_some_and(|(_, until)| now < *until);
        if follow {
            grant.pending_popup = Some((tab.to_owned(), now.saturating_add(30_000)));
        }
        (external, follow)
    }

    // Only registered, actively controlled browser tabs are restricted.
    pub fn allow_navigation(&self, label: &str, target: Option<&str>) -> bool {
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        if let Some(tab) = label.strip_prefix("resource-browser-native_") {
            let id = format!("native_{tab}");
            if let Some(child) = guard.native.get_mut(&id) {
                if target
                    .and_then(|url| policy::page_origin(url).ok())
                    .as_ref()
                    != Some(&child.origin)
                {
                    child.pending = None;
                }
            }
        }
        // A redirect through a different origin cancels a pending transfer,
        // even if a later redirect returns to the approved site.
        if let Some(tab) = label
            .strip_prefix("resource-browser-")
            .filter(|id| id.starts_with("popup_"))
        {
            for grant in guard.grants.values_mut() {
                if grant
                    .pending_popup
                    .as_ref()
                    .is_some_and(|(id, _)| id == tab)
                    && target
                        .and_then(|url| policy::page_origin(url).ok())
                        .as_ref()
                        != Some(&grant.origin)
                {
                    grant.pending_popup = None;
                }
            }
        }
        let Some(id) = guard.by_label.get(label).cloned() else {
            return true;
        };
        let Some(grant) = guard
            .grant_by_view
            .get(&id)
            .and_then(|gid| guard.grants.get(gid))
        else {
            return true;
        };
        let Some(target) = target else { return false };
        let sid = grant.session_id.clone();
        if policy::page_origin(target).ok().as_ref() != Some(&grant.origin) {
            Self::drop_grant_for_session(&mut guard, &sid);
            return false;
        }
        Self::cancel_waiters(&mut guard, &id);
        true
    }

    pub fn end_turn(&self, session_id: &str) {
        let mut guard = self.inner.lock();
        let Some(id) = guard.grant_by_session.get(session_id).cloned() else {
            return;
        };
        let Some(grant) = guard.grants.get_mut(&id) else {
            return;
        };
        match grant.level {
            Level::Read => {}
            Level::Interact => Self::drop_grant_for_session(&mut guard, session_id),
            Level::Trusted => {
                // Keep the user's grant, never the previous turn's refs or queued work.
                grant.epoch = grant.epoch.wrapping_add(1);
                let view = grant.view_id.clone();
                Self::cancel_waiters(&mut guard, &view);
            }
        }
    }

    pub fn revoke_session(&self, session_id: &str) {
        let mut guard = self.inner.lock();
        if let Some(token) = guard.session_token.remove(session_id) {
            guard.connections.remove(&token);
        }
        Self::drop_grant_for_session(&mut guard, session_id);
    }

    pub fn token_known(&self, token: &str) -> bool {
        let guard = self.inner.lock();
        guard
            .connections
            .keys()
            .any(|item| constant_time_eq(item, token))
    }

    pub fn revoke_grants(&self) {
        let mut guard = self.inner.lock();
        let sessions: Vec<_> = guard.grant_by_session.keys().cloned().collect();
        for session in sessions {
            Self::drop_grant_for_session(&mut guard, &session);
        }
    }

    pub fn revoke_all(&self) {
        let mut guard = self.inner.lock();
        let sessions: Vec<String> = guard.grant_by_session.keys().cloned().collect();
        for session in sessions {
            Self::drop_grant_for_session(&mut guard, &session);
        }
        guard.connections.clear();
        guard.session_token.clear();
        let pending: Vec<PendingApproval> = guard.approvals.drain().map(|(_, p)| p).collect();
        drop(guard);
        for pending in pending {
            let _ = pending.sender.send(false);
        }
    }

    pub fn attach(
        &self,
        window: &str,
        tab_id: &str,
        client_seq: u64,
    ) -> Result<AttachResult, Fail> {
        self.ensure_window(window)?;
        let label = native_label(tab_id)?;
        let mut guard = self.inner.lock();
        if let Some(view_id) = guard.by_label.get(&label).cloned() {
            if let Some(view) = guard.views.get(&view_id) {
                if view.window_label != window {
                    return Err(fail(VIEW_BUSY));
                }
                if client_seq <= view.client_seq {
                    return Ok(AttachResult {
                        ignored: true,
                        view_id: view.view_id.clone(),
                        generation: view.generation,
                        client_seq: view.client_seq,
                    });
                }
            }
        }
        if let Some(old) = guard.by_label.remove(&label) {
            Self::destroy_view(&mut guard, &old);
        }
        let view_id = guard.nid("v");
        let generation = guard.next;
        guard.views.insert(
            view_id.clone(),
            View {
                view_id: view_id.clone(),
                window_label: window.to_string(),
                tab_id: tab_id.to_string(),
                native_label: label.clone(),
                generation,
                client_seq,
                visible: true,
                seq: 0,
                stuck: false,
                timeouts: 0,
            },
        );
        guard.by_label.insert(label, view_id.clone());
        guard.by_tab.insert(tab_id.to_string(), view_id.clone());
        guard.slots.entry(view_id.clone()).or_insert_with(|| Slot {
            owner: None,
            next_ticket: 1,
            waiters: VecDeque::new(),
        });
        Ok(AttachResult {
            ignored: false,
            view_id,
            generation,
            client_seq,
        })
    }

    pub fn detach(&self, window: &str, view_id: &str, generation: u64) -> Result<(), Fail> {
        self.ensure_window(window)?;
        let mut guard = self.inner.lock();
        let Some(view) = guard.views.get(view_id) else {
            return Ok(());
        };
        if view.window_label != window || view.generation != generation {
            return Ok(());
        }
        let id = view_id.to_string();
        Self::destroy_view(&mut guard, &id);
        Ok(())
    }

    pub fn set_visible(
        &self,
        window: &str,
        view_id: &str,
        generation: u64,
        visible: bool,
    ) -> Result<AutomationState, Fail> {
        self.ensure_window(window)?;
        let mut guard = self.inner.lock();
        let Some(view) = guard.views.get_mut(view_id) else {
            return Err(fail(VIEW_GONE));
        };
        if view.window_label != window || view.generation != generation {
            return Err(fail(VIEW_GONE));
        }
        view.visible = visible;
        let tab = view.tab_id.clone();
        if !visible {
            Self::pause_children(&mut guard, &tab);
        }
        if visible {
            if let Some(gid) = guard.grant_by_view.get(view_id).cloned() {
                if let Some(grant) = guard.grants.get_mut(&gid) {
                    grant.pending_popup = None;
                }
            }
        } else {
            Self::cancel_waiters(&mut guard, view_id);
            if let Some(gid) = guard.grant_by_view.get(view_id).cloned() {
                if let Some(grant) = guard.grants.get_mut(&gid) {
                    grant.paused = true;
                    grant.confirming = false;
                    grant.epoch = grant.epoch.wrapping_add(1);
                }
            }
        }
        drop(guard);
        Ok(self.state(window, &tab))
    }

    pub fn state(&self, window: &str, tab_id: &str) -> AutomationState {
        let enabled = feature_enabled();
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        let platform_ok = platform_supported();
        let view_id = guard.by_tab.get(tab_id).cloned();
        let view = view_id.as_ref().and_then(|id| guard.views.get(id));
        let owned = view.is_some_and(|view| view.window_label == window);
        let grant = view_id
            .as_ref()
            .and_then(|id| guard.grant_by_view.get(id))
            .and_then(|gid| guard.grants.get(gid));
        let mode = if owned {
            mode_of(grant, self.clock.now_ms())
        } else {
            Mode::Manual
        };
        let approval = guard.approvals.iter().find_map(|(id, pending)| {
            if owned && Some(&pending.view_id) == view_id.as_ref() {
                Some(ApprovalView {
                    approval_id: id.clone(),
                    enter_text: pending.enter_text.clone(),
                    terminal: pending.terminal,
                    view_id: pending.view_id.clone(),
                    generation: pending.generation,
                    origin: pending.origin.clone(),
                    role: pending.role.clone(),
                    name: pending.name.clone(),
                })
            } else {
                None
            }
        });
        AutomationState {
            eligible_origin: None,
            can_remember_site: false,
            enabled,
            platform_ok,
            mode,
            bound: owned && grant.is_some() && mode != Mode::Manual,
            view_id: if owned { view_id } else { None },
            generation: if owned {
                view.map(|v| v.generation).unwrap_or(0)
            } else {
                0
            },
            seq: if owned {
                view.map(|v| v.seq).unwrap_or(0)
            } else {
                0
            },
            session_title: grant.filter(|_| owned).map(|g| g.title.clone()),
            origin: grant.filter(|_| owned).map(|g| g.origin.clone()),
            expires_at_ms: grant.filter(|_| owned).and_then(|g| g.expires_at),
            can_pause: matches!(mode, Mode::ReadOnly | Mode::Interactive | Mode::Trusted),
            can_resume: mode == Mode::Paused,
            can_takeover: owned && grant.is_some(),
            can_grant_read: enabled
                && platform_ok
                && owned
                && view.is_some_and(|v| v.visible && !v.stuck),
            can_grant_interact: enabled
                && platform_ok
                && owned
                && view.is_some_and(|v| v.visible && !v.stuck),
            approval,
        }
    }

    fn expire_grants(&self, guard: &mut Inner) {
        let now = self.clock.now_ms();
        let expired: Vec<_> = guard
            .grants
            .values()
            .filter(|g| g.expired(now))
            .map(|g| g.session_id.clone())
            .collect();
        for session in expired {
            Self::drop_grant_for_session(guard, &session);
        }
    }

    /// Look up the actual page, including redirects. Never send the path/query to the UI.
    pub fn page_state(
        &self,
        window: &str,
        tab_id: &str,
        driver: &dyn PageDriver,
    ) -> AutomationState {
        let mut state = self.state(window, tab_id);
        let eligible = (|| {
            if !state.can_grant_read {
                return None;
            }
            let url = driver.current_url(&native_label(tab_id).ok()?).ok()?;
            let origin = policy::page_origin(&url).ok()?;
            let (access, remember) = current_policy(&origin)?.access(&origin)?;
            Some((origin, access, remember))
        })();
        if let Some((origin, access, remember)) = eligible {
            state.eligible_origin = Some(origin);
            state.can_grant_interact &= access == policy::Access::Interact;
            state.can_remember_site = remember;
        } else {
            state.can_grant_read = false;
            state.can_grant_interact = false;
        }
        state
    }

    pub fn bind_grant(
        &self,
        window: &str,
        tab_id: &str,
        session_id: &str,
        project_id: &str,
        title: &str,
        mode: &str,
        expected_origin: &str,
        lookup: impl FnOnce(&str) -> Option<policy::SitePolicy>,
        driver: &dyn PageDriver,
    ) -> Result<GrantResult, Fail> {
        self.ensure_window(window)?;
        let level = match mode {
            "read" => Level::Read,
            "interact" => Level::Interact,
            "trusted" | "trustedPopups" | "trustedWindows" | "trustedAll" | "inheritPopup" => {
                Level::Trusted
            }
            _ => return Err(fail(ACTION_DENIED)),
        };
        let expected = policy::page_origin(expected_origin).map_err(|_| fail(ORIGIN_DENIED))?;
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        let view_id = guard
            .by_tab
            .get(tab_id)
            .cloned()
            .ok_or_else(|| fail(VIEW_GONE))?;
        let view = guard.views.get(&view_id).ok_or_else(|| fail(VIEW_GONE))?;
        if view.window_label != window {
            return Err(fail(ACTION_DENIED));
        }
        let label = view.native_label.clone();
        let generation = view.generation;
        if let Some(gid) = guard.grant_by_view.get(&view_id).cloned() {
            if let Some(existing) = guard.grants.get(&gid) {
                if existing.session_id != session_id {
                    return Err(fail(VIEW_BUSY));
                }
            }
        }
        drop(guard);
        let live = driver.current_url(&label).map_err(|_| fail(VIEW_GONE))?;
        let origin = policy::page_origin(&live).map_err(|_| fail(ORIGIN_DENIED))?;
        if origin != expected {
            return Err(fail(ORIGIN_DENIED));
        }
        let mut guard = self.inner.lock();
        // Under the grant lock so a concurrent settings save always invalidates stale grants.
        let (access, _) = lookup(&origin)
            .and_then(|p| p.access(&origin))
            .ok_or_else(|| fail(ORIGIN_DENIED))?;
        if level != Level::Read && access == policy::Access::Read {
            return Err(fail(ACTION_DENIED));
        }
        let still_mounted = guard
            .views
            .get(&view_id)
            .is_some_and(|view| view.window_label == window && view.generation == generation);
        if !still_mounted {
            return Err(fail(VIEW_GONE));
        }
        // Recheck both owners after the native URL lookup released the lock.
        let view = &guard.views[&view_id];
        if !view.visible || view.stuck {
            return Err(fail(PAUSED));
        }
        if guard
            .grant_by_view
            .get(&view_id)
            .and_then(|id| guard.grants.get(id))
            .is_some_and(|g| g.session_id != session_id)
        {
            return Err(fail(VIEW_BUSY));
        }
        let previous = guard
            .grant_by_session
            .get(session_id)
            .and_then(|id| guard.grants.get(id));
        let same_family = previous.is_some_and(|g| {
            g.window_label == window
                && g.project_id == project_id
                && guard.views.get(&g.view_id).is_some_and(|old| {
                    Self::root(&guard, &old.tab_id) == Self::root(&guard, tab_id)
                })
        });
        if guard.native.contains_key(tab_id) && !Self::root_visible(&guard, tab_id) {
            return Err(fail(PAUSED));
        }
        let hidden_owner = previous.is_some_and(|g| {
            g.window_label == window
                && g.project_id == project_id
                && g.paused
                && guard.views.get(&g.view_id).is_some_and(|v| !v.visible)
        });
        if previous.is_some_and(|g| g.view_id != view_id) && !hidden_owner && !same_family {
            return Err(fail(VIEW_BUSY));
        }
        let inherited_windows =
            mode == "inheritPopup" && previous.is_some_and(|g| g.follow_windows);
        if mode == "inheritPopup"
            && !(hidden_owner
                && previous.is_some_and(|g| {
                    g.level == Level::Trusted
                        && g.follow_popups
                        && g.origin == origin
                        && g.pending_popup
                            .as_ref()
                            .is_some_and(|(id, until)| id == tab_id && self.clock.now_ms() < *until)
                }))
        {
            return Err(fail(ACTION_DENIED));
        }
        if !guard
            .session_token
            .get(session_id)
            .and_then(|t| guard.connections.get(t))
            .is_some_and(|c| c.project_id == project_id)
        {
            return Err(fail(NOT_BOUND));
        }
        Self::drop_grant_for_session(&mut guard, session_id);
        let expires_at = match level {
            Level::Read => Some(self.limits.read_ttl),
            Level::Interact => Some(self.limits.interact_ttl),
            Level::Trusted => None,
        }
        .map(|ttl| self.clock.now_ms().saturating_add(ttl.as_millis() as u64));
        let id = guard.nid("g");
        guard.grants.insert(
            id.clone(),
            Grant {
                id: id.clone(),
                session_id: session_id.to_string(),
                project_id: project_id.to_string(),
                view_id: view_id.clone(),
                window_label: window.to_string(),
                origin: origin.clone(),
                level,
                follow_popups: matches!(mode, "trustedPopups" | "trustedAll" | "inheritPopup"),
                follow_windows: inherited_windows
                    || matches!(mode, "trustedWindows" | "trustedAll"),
                pending_popup: None,
                epoch: 1,
                expires_at,
                paused: false,
                confirming: false,
                title: policy::clip_chars(title, 80),
            },
        );
        guard.grant_by_view.insert(view_id.clone(), id.clone());
        guard.grant_by_session.insert(session_id.to_string(), id);
        let mode = level.mode();
        Ok(GrantResult {
            mode,
            view_id,
            generation,
            origin,
            expires_at_ms: expires_at,
            session_title: policy::clip_chars(title, 80),
        })
    }

    pub fn control(
        &self,
        window: &str,
        view_id: &str,
        generation: u64,
        op: &str,
    ) -> Result<AutomationState, Fail> {
        self.ensure_window(window)?;
        let mut guard = self.inner.lock();
        let view = guard.views.get(view_id).ok_or_else(|| fail(VIEW_GONE))?;
        if view.window_label != window || view.generation != generation {
            return Err(fail(VIEW_GONE));
        }
        if op == "resumeReadOnly" && (!view.visible || !Self::root_visible(&guard, &view.tab_id)) {
            return Err(fail(PAUSED));
        }
        let tab = view.tab_id.clone();
        let gid = guard.grant_by_view.get(view_id).cloned();
        match op {
            "pause" => {
                if let Some(gid) = gid {
                    if let Some(grant) = guard.grants.get_mut(&gid) {
                        grant.pending_popup = None;
                        grant.paused = true;
                        grant.confirming = false;
                        grant.epoch = grant.epoch.wrapping_add(1);
                    }
                }
                if let Some(active) = guard
                    .grant_by_view
                    .get(view_id)
                    .and_then(|gid| guard.grants.get(gid))
                    .map(|g| g.view_id.clone())
                {
                    Self::cancel_waiters(&mut guard, &active);
                }
                Self::cancel_waiters(&mut guard, view_id);
            }
            "resumeReadOnly" => {
                let Some(gid) = gid else {
                    return Err(fail(NOT_BOUND));
                };
                let now = self.clock.now_ms();
                let grant = guard.grants.get_mut(&gid).ok_or_else(|| fail(NOT_BOUND))?;
                if grant.expired(now) {
                    let session = grant.session_id.clone();
                    Self::drop_grant_for_session(&mut guard, &session);
                    return Err(fail(GRANT_EXPIRED));
                }
                grant.paused = false;
                grant.confirming = false;
                grant.level = Level::Read;
                grant.follow_popups = false;
                grant.follow_windows = false;
                grant.pending_popup = None;
                grant.expires_at.get_or_insert_with(|| {
                    now.saturating_add(self.limits.read_ttl.as_millis() as u64)
                });
                grant.epoch = grant.epoch.wrapping_add(1);
                guard.snapshots.remove(view_id);
            }
            "takeover" | "revoke" => {
                if let Some(gid) = gid {
                    if let Some(grant) = guard.grants.get(&gid) {
                        let session = grant.session_id.clone();
                        Self::drop_grant_for_session(&mut guard, &session);
                    }
                }
                Self::cancel_waiters(&mut guard, view_id);
                guard.snapshots.remove(view_id);
            }
            _ => return Err(fail(UNSUPPORTED)),
        }
        drop(guard);
        Ok(self.state(window, &tab))
    }

    pub fn decide(&self, window: &str, approval_id: &str, allow: bool) -> Result<(), Fail> {
        self.ensure_window(window)?;
        let mut guard = self.inner.lock();
        let Some(pending) = guard.approvals.remove(approval_id) else {
            return Err(fail(APPROVAL_EXPIRED));
        };
        if pending.window_label != window {
            guard.approvals.insert(approval_id.to_string(), pending);
            return Err(fail(ACTION_DENIED));
        }
        let grant = guard
            .grant_by_view
            .get(&pending.view_id)
            .and_then(|gid| guard.grants.get(gid));
        let fresh = grant.is_some_and(|grant| {
            grant.epoch == pending.epoch && !grant.paused && !grant.expired(self.clock.now_ms())
        }) && guard
            .snapshots
            .get(&pending.view_id)
            .is_some_and(|snap| snap.id == pending.snapshot_id);
        if !fresh {
            let _ = pending.sender.send(false);
            return Err(fail(APPROVAL_EXPIRED));
        }
        let _ = pending.sender.send(allow);
        Ok(())
    }

    pub fn execute(
        &self,
        token: &str,
        request: ActionRequest,
        driver: &dyn PageDriver,
        emit: &mut dyn FnMut(Outgoing),
    ) -> ActionBody {
        let started = self.clock.now_ms();
        let action_id = request.action_id.clone();
        if request.v != 1 || !valid_action_id(&action_id) {
            return ActionBody::err(action_id, 0, &fail(ACTION_DENIED));
        }
        let hash = self.request_hash(&request.tool, &request.args);
        let conn = {
            let mut guard = self.inner.lock();
            let Some(conn) = guard.connections.get_mut(token) else {
                return ActionBody::err(action_id, 0, &fail(NOT_BOUND));
            };
            let now = self.clock.now_ms();
            if now.saturating_sub(conn.window_ms) > 10_000 {
                conn.window_ms = now;
                conn.hits = 0;
            }
            conn.hits += 1;
            if conn.hits > 40 {
                let retry = !tool_is_write(&request.tool);
                let mut denied = fail(VIEW_BUSY);
                denied.retry = retry;
                return ActionBody::err(action_id, 0, &denied);
            }
            (conn.session_id.clone(), conn.project_id.clone())
        };
        if windows::is_window_tool(&request.tool) {
            return match self.window_tool(token, &conn.0, &request, driver) {
                Ok(value) => ActionBody::ok(action_id, self.elapsed(started), value),
                Err(err) => ActionBody::err(action_id, self.elapsed(started), &err),
            };
        }
        if request.tool == "browser_status" {
            return self.status_body(&action_id, &conn.0, started);
        }
        let prepared = match self.prepare(token, &conn.0, &conn.1, &request.tool) {
            Ok(value) => value,
            Err(err) => return ActionBody::err(action_id, self.elapsed(started), &err),
        };
        if request
            .args
            .get("windowId")
            .is_some_and(|id| id.as_str() != Some(&prepared.view_id))
        {
            return ActionBody::err(action_id, self.elapsed(started), &fail(VIEW_GONE));
        }
        // The window selector belongs to the host, never to the DOM driver.
        let mut request = request;
        if let Some(args) = request.args.as_object_mut() {
            args.remove("windowId");
        }
        let view_id = prepared.view_id.clone();
        let ticket = match self.acquire(&view_id, prepared.epoch) {
            Ok(ticket) => ticket,
            Err(err) => return ActionBody::err(action_id, self.elapsed(started), &err),
        };
        // Check replay inside the page queue. A duplicate may already be in flight.
        let body = (|| {
            if let Err(err) = self.ensure_same_epoch(&prepared) {
                return ActionBody::err(action_id, self.elapsed(started), &err);
            }
            let key = format!("{}:{}:{}", prepared.grant_id, prepared.epoch, action_id);
            {
                let guard = self.inner.lock();
                if !self.is_current(&guard, &prepared) {
                    return ActionBody::err(action_id, 0, &fail(PAUSED));
                }
                if let Some(memo) = guard.memos.get(&key) {
                    if memo.hash != hash {
                        return ActionBody::err(action_id, 0, &fail(ACTION_DENIED));
                    }
                    return memo.body.clone();
                }
            }
            let write = tool_is_write(&request.tool);
            let mut body = self.perform(&prepared, request, driver, emit, started);
            let mut guard = self.inner.lock();
            if self.is_current(&guard, &prepared) {
                Self::remember(&mut guard, &key, &hash, &body);
            } else if body.status == "ok" {
                body = ActionBody::err(
                    action_id,
                    self.elapsed(started),
                    &fail(if write { OUTCOME_UNKNOWN } else { PAUSED }),
                );
            }
            body
        })();
        self.release(&view_id, ticket);
        body
    }

    fn status_body(&self, action_id: &str, session_id: &str, started: u64) -> ActionBody {
        let guard = self.inner.lock();
        let grant = guard
            .grant_by_session
            .get(session_id)
            .and_then(|gid| guard.grants.get(gid));
        let mode = mode_of(grant, self.clock.now_ms());
        let (state, mut operations) = match mode {
            Mode::Manual => ("unbound", vec!["browser_status"]),
            Mode::Paused | Mode::Confirming => ("paused", vec!["browser_status"]),
            Mode::ReadOnly => (
                "ready",
                vec!["browser_status", "browser_snapshot", "browser_wait"],
            ),
            Mode::Interactive | Mode::Trusted => (
                "ready",
                vec![
                    "browser_status",
                    "browser_snapshot",
                    "browser_wait",
                    "browser_navigate",
                    "browser_fill",
                    "browser_click",
                    "browser_press",
                    "browser_select",
                    "browser_scroll",
                ],
            ),
        };
        if state == "ready" {
            operations.extend([
                "browser_windows",
                "browser_window_status",
                "browser_wait_window",
                "browser_switch_window",
            ]);
            if mode == Mode::Trusted {
                operations.push("browser_close_window");
            }
        }
        ActionBody::ok(
            action_id.to_string(),
            self.clock.now_ms().saturating_sub(started),
            json!({ "state": state, "mode": mode, "operations": operations,
                "windowId": grant.map(|g| &g.view_id),
                "popup": grant.and_then(|g| guard.views.get(&g.view_id))
                    .is_some_and(|v| v.tab_id.starts_with("popup_") || guard.native.contains_key(&v.tab_id)),
                "switchingToPopup": grant.is_some_and(|g| g.pending_popup.as_ref()
                    .is_some_and(|(_, until)| self.clock.now_ms() < *until)),
            }),
        )
    }

    fn prepare(
        &self,
        token: &str,
        session_id: &str,
        project_id: &str,
        tool: &str,
    ) -> Result<Prepared, Fail> {
        let mut guard = self.inner.lock();
        if guard.session_token.get(session_id).map(String::as_str) != Some(token) {
            return Err(fail(NOT_BOUND));
        }
        let gid = guard
            .grant_by_session
            .get(session_id)
            .cloned()
            .ok_or_else(|| fail(NOT_BOUND))?;
        let now = self.clock.now_ms();
        let grant = guard.grants.get(&gid).ok_or_else(|| fail(NOT_BOUND))?;
        if grant.project_id != project_id {
            return Err(fail(NOT_BOUND));
        }
        if grant.expired(now) {
            Self::drop_grant_for_session(&mut guard, session_id);
            return Err(fail(GRANT_EXPIRED));
        }
        if grant.paused || grant.confirming {
            return Err(fail(PAUSED));
        }
        let view = guard
            .views
            .get(&grant.view_id)
            .ok_or_else(|| fail(VIEW_GONE))?;
        if view.stuck {
            return Err(fail(BRIDGE_UNAVAILABLE));
        }
        if !view.visible || !Self::root_visible(&guard, &view.tab_id) {
            return Err(fail(PAUSED));
        }
        if tool_is_write(tool) && grant.level == Level::Read {
            return Err(fail(ACTION_DENIED));
        }
        if !known_tool(tool) {
            return Err(fail(UNSUPPORTED));
        }
        Ok(Prepared {
            level: grant.level,
            grant_id: gid,
            view_id: view.view_id.clone(),
            generation: view.generation,
            window_label: view.window_label.clone(),
            native_label: view.native_label.clone(),
            origin: grant.origin.clone(),
            epoch: grant.epoch,
            session_id: session_id.to_string(),
        })
    }

    fn perform(
        &self,
        prepared: &Prepared,
        request: ActionRequest,
        driver: &dyn PageDriver,
        emit: &mut dyn FnMut(Outgoing),
        started: u64,
    ) -> ActionBody {
        self.emit_phase(
            &prepared,
            &request.action_id,
            "running",
            &request.tool,
            None,
            started,
            emit,
        );
        let result = match request.tool.as_str() {
            "browser_snapshot" => self.do_snapshot(&prepared, &request, driver),
            "browser_wait" => self.do_wait(&prepared, &request, driver),
            "browser_navigate" => self.do_navigate(&prepared, &request, driver),
            "browser_fill" | "browser_click" | "browser_press" | "browser_select"
            | "browser_scroll" => self.do_act(&prepared, &request, driver, emit),
            _ => Err(fail(UNSUPPORTED)),
        };
        let elapsed = self.elapsed(started);
        let body = match result {
            Ok(data) => {
                self.emit_phase(
                    &prepared,
                    &request.action_id,
                    "done",
                    &request.tool,
                    None,
                    started,
                    emit,
                );
                ActionBody::ok(request.action_id, elapsed, self.clip_result(data))
            }
            Err(err) => {
                self.emit_phase(
                    &prepared,
                    &request.action_id,
                    "failed",
                    &request.tool,
                    Some(err.code.to_string()),
                    started,
                    emit,
                );
                ActionBody::err(request.action_id, elapsed, &err)
            }
        };
        body
    }

    fn do_snapshot(
        &self,
        prepared: &Prepared,
        request: &ActionRequest,
        driver: &dyn PageDriver,
    ) -> Result<Value, Fail> {
        let args: SnapshotArgs =
            serde_json::from_value(request.args.clone()).map_err(|_| fail(ACTION_DENIED))?;
        if let Some(scope) = args.scope.as_deref() {
            if scope != "interactive" && scope != "page" {
                return Err(fail(UNSUPPORTED));
            }
        }
        self.ensure_origin(prepared, driver)?;
        if let Some(cursor) = args.cursor.as_deref() {
            return self.snapshot_cursor(prepared, cursor, driver);
        }
        let limit = args.limit.unwrap_or(80);
        if !(1..=80).contains(&limit) {
            return Err(fail(ACTION_DENIED));
        }
        let value = self.observe(prepared, driver, 0, limit)?;
        self.store_snapshot(prepared, &value, 0)
    }

    fn snapshot_cursor(
        &self,
        prepared: &Prepared,
        cursor: &str,
        driver: &dyn PageDriver,
    ) -> Result<Value, Fail> {
        let (snap_id, offset) = cursor.split_once(':').ok_or_else(|| fail(STALE_REF))?;
        let offset: u32 = offset.parse().map_err(|_| fail(STALE_REF))?;
        let current = {
            let guard = self.inner.lock();
            guard
                .snapshots
                .get(&prepared.view_id)
                .map(|snap| snap.id.clone())
        };
        if current.as_deref() != Some(snap_id) {
            return Err(fail(DOCUMENT_CHANGED));
        }
        let value = self.observe(prepared, driver, offset, 80)?;
        let doc_now = value.get("doc").and_then(|v| v.as_str()).unwrap_or("");
        {
            let guard = self.inner.lock();
            let snap = guard
                .snapshots
                .get(&prepared.view_id)
                .ok_or_else(|| fail(DOCUMENT_CHANGED))?;
            if snap.doc != doc_now || value["path"] != snap.path || snap.next_offset != Some(offset)
            {
                return Err(fail(DOCUMENT_CHANGED));
            }
        }
        self.store_snapshot(prepared, &value, offset)
    }

    fn do_wait(
        &self,
        prepared: &Prepared,
        request: &ActionRequest,
        driver: &dyn PageDriver,
    ) -> Result<Value, Fail> {
        let args: WaitArgs =
            serde_json::from_value(request.args.clone()).map_err(|_| fail(ACTION_DENIED))?;
        validate_condition(&args.condition)?;
        let timeout = args.timeout_ms.unwrap_or(5_000).clamp(200, 15_000);
        let deadline = self.clock.now_ms().saturating_add(timeout);
        let mut interval = 200u64;
        loop {
            self.ensure_same_epoch(prepared)?;
            self.ensure_origin(prepared, driver)?;
            let observed = self.observe(prepared, driver, 0, 80)?;
            if condition_met(&args.condition, &observed) {
                let _ = self.store_snapshot(prepared, &observed, 0)?;
                return Ok(json!({
                    "matched": true,
                    "elapsedMs": timeout.saturating_sub(deadline.saturating_sub(self.clock.now_ms())),
                    "path": observed.get("path").and_then(|v| v.as_str()).unwrap_or(""),
                }));
            }
            if self.clock.now_ms() >= deadline {
                return Err(fail(WAIT_TIMEOUT));
            }
            let sleep_for = interval.min(deadline.saturating_sub(self.clock.now_ms()));
            if sleep_for == 0 {
                continue;
            }
            std::thread::sleep(Duration::from_millis(sleep_for));
            interval = (interval + 100).min(500);
        }
    }

    fn do_navigate(
        &self,
        prepared: &Prepared,
        request: &ActionRequest,
        driver: &dyn PageDriver,
    ) -> Result<Value, Fail> {
        let args: NavigateArgs =
            serde_json::from_value(request.args.clone()).map_err(|_| fail(ACTION_DENIED))?;
        let current = self.ensure_origin(prepared, driver)?;
        let next =
            policy::same_origin_url(&current, &args.path).map_err(|_| fail(ORIGIN_DENIED))?;
        self.ensure_same_epoch(prepared)?;
        driver
            .navigate(&prepared.native_label, &next)
            .map_err(|err| {
                if driver::eval_timed_out(&err) {
                    self.mark_stuck(&prepared.view_id);
                    fail(OUTCOME_UNKNOWN)
                } else {
                    fail(VIEW_GONE)
                }
            })?;
        if self.ensure_same_epoch(prepared).is_err() {
            return Err(fail(OUTCOME_UNKNOWN));
        }
        self.invalidate_snapshot(&prepared.view_id);
        let path = policy::page_origin(&next).ok().and_then(|_| {
            url::Url::parse(&next)
                .ok()
                .map(|url| url.path().to_string())
        });
        Ok(json!({ "path": path.unwrap_or_else(|| "/".into()) }))
    }

    fn do_act(
        &self,
        prepared: &Prepared,
        request: &ActionRequest,
        driver: &dyn PageDriver,
        emit: &mut dyn FnMut(Outgoing),
    ) -> Result<Value, Fail> {
        let live = self.ensure_origin(prepared, driver)?;
        if request.tool == "browser_scroll" {
            let args: ScrollArgs =
                serde_json::from_value(request.args.clone()).map_err(|_| fail(ACTION_DENIED))?;
            if args.direction != "up" && args.direction != "down" {
                return Err(fail(ACTION_DENIED));
            }
            if !(1..=3).contains(&args.screens) {
                return Err(fail(ACTION_DENIED));
            }
            let payload = json!({
                "op": "scroll",
                "direction": args.direction,
                "screens": args.screens,
            });
            let value = self.act_eval(prepared, driver, &payload, true)?;
            return Ok(json!({
                "atBoundary": value.get("atBoundary").and_then(|v| v.as_bool()).unwrap_or(false),
                "scrollY": value.get("scrollY").and_then(|v| v.as_i64()).unwrap_or(0),
            }));
        }
        let (snapshot_id, refer, option_ref, text) = match request.tool.as_str() {
            "browser_fill" => {
                let args: FillArgs = serde_json::from_value(request.args.clone())
                    .map_err(|_| fail(ACTION_DENIED))?;
                if args.text.len() > 2048 {
                    return Err(fail(ACTION_DENIED));
                }
                (args.snapshot_id, args.refer, None, Some(args.text))
            }
            "browser_press" => {
                let args: PressArgs = serde_json::from_value(request.args.clone())
                    .map_err(|_| fail(ACTION_DENIED))?;
                if args.key != "Enter"
                    || args.expected_text.trim().is_empty()
                    || args.expected_text.len() > 2048
                    || args.expected_text.chars().any(|c| {
                        c.is_control()
                            || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                    })
                {
                    return Err(fail(ACTION_DENIED));
                }
                (args.snapshot_id, args.refer, None, Some(args.expected_text))
            }
            "browser_click" => {
                let args: ClickArgs = serde_json::from_value(request.args.clone())
                    .map_err(|_| fail(ACTION_DENIED))?;
                (args.snapshot_id, args.refer, None, None)
            }
            "browser_select" => {
                let args: SelectArgs = serde_json::from_value(request.args.clone())
                    .map_err(|_| fail(ACTION_DENIED))?;
                (args.snapshot_id, args.refer, Some(args.option_ref), None)
            }
            _ => return Err(fail(UNSUPPORTED)),
        };
        let element = self.lookup(prepared, &snapshot_id, &refer)?;
        if element.sensitive || !element.actionable {
            return Err(fail(ACTION_DENIED));
        }
        let option = if request.tool == "browser_select" {
            let option_ref = option_ref.ok_or_else(|| fail(ACTION_DENIED))?;
            let option = self.lookup(prepared, &snapshot_id, &option_ref)?;
            if option.role != "option" {
                return Err(fail(UNSUPPORTED));
            }
            if !option.actionable {
                return Err(fail(ACTION_DENIED));
            }
            Some(option)
        } else {
            None
        };
        let press = request.tool == "browser_press";
        if press && element.tag != "input" {
            return Err(fail(ACTION_DENIED));
        }
        // A broadcast field can submit to more than the visible terminal.
        // Use the host's live path too, even if the page omits a label.
        let terminal = press && terminal_input(&live, &element.name);
        if terminal
            || ((press || request.tool == "browser_click") && prepared.level != Level::Trusted)
        {
            self.approve_action(
                prepared,
                &snapshot_id,
                &element,
                &request.action_id,
                text.as_deref(),
                terminal,
                emit,
            )?;
            self.lookup(prepared, &snapshot_id, &refer)?;
        }
        let (path, doc) = {
            let guard = self.inner.lock();
            guard
                .snapshots
                .get(&prepared.view_id)
                .map(|snap| (snap.path.clone(), snap.doc.clone()))
                .ok_or_else(|| fail(STALE_REF))?
        };
        let op = match request.tool.as_str() {
            "browser_fill" => "fill",
            "browser_click" => "click",
            "browser_press" => "press",
            "browser_select" => "select",
            _ => return Err(fail(UNSUPPORTED)),
        };
        let mut payload = json!({
            "op": op,
            "tag": element.tag,
            "role": element.role,
            "name": element.name,
            "nth": element.nth,
            "matchCount": element.match_count,
            "path":path,"doc":doc,"nodeId":element.node_id,
        });
        if let Some(text) = text {
            payload[if press { "expectedText" } else { "text" }] = Value::String(text);
        }
        if let Some(option) = option {
            payload["optionIndex"] = json!(option.option_index);
            payload["optionId"] = json!(option.node_id);
            payload["optionName"] = json!(option.name);
        }
        let value = self.act_eval(prepared, driver, &payload, true)?;
        match request.tool.as_str() {
            "browser_fill" => Ok(json!({
                "accepted": value.get("accepted").and_then(|v| v.as_bool()).unwrap_or(false),
                "ref": refer,
                "needsObserve": true,
            })),
            "browser_press" => Ok(json!({
                "key": "Enter", "dispatched": true, "needsObserve": true,
                "submissionVerified": false,
            })),
            "browser_click" => Ok(json!({
                "dispatched": true,
                "changed": value.get("changed").and_then(|v| v.as_bool()).unwrap_or(false),
            })),
            _ => Ok(json!({
                "accepted": value.get("accepted").and_then(|v| v.as_bool()).unwrap_or(false),
                "ref": refer,
            })),
        }
    }

    fn approve_action(
        &self,
        prepared: &Prepared,
        snapshot_id: &str,
        element: &StoredEl,
        action_id: &str,
        enter_text: Option<&str>,
        terminal: bool,
        emit: &mut dyn FnMut(Outgoing),
    ) -> Result<(), Fail> {
        let (tx, rx) = mpsc::channel();
        let approval_id = {
            let mut guard = self.inner.lock();
            let gid = guard
                .grant_by_view
                .get(&prepared.view_id)
                .cloned()
                .ok_or_else(|| fail(NOT_BOUND))?;
            let (epoch, origin) = {
                let grant = guard.grants.get_mut(&gid).ok_or_else(|| fail(NOT_BOUND))?;
                if gid != prepared.grant_id
                    || grant.epoch != prepared.epoch
                    || grant.expired(self.clock.now_ms())
                {
                    return Err(fail(PAUSED));
                }
                grant.confirming = true;
                (grant.epoch, grant.origin.clone())
            };
            let id = guard.nid("p");
            let fingerprint = format!(
                "{}|{}|{}|{}",
                element.role, element.name, element.tag, element.nth
            );
            guard.approvals.insert(
                id.clone(),
                PendingApproval {
                    enter_text: enter_text.map(str::to_owned),
                    terminal,
                    sender: tx,
                    epoch,
                    generation: prepared.generation,
                    snapshot_id: snapshot_id.to_string(),
                    fingerprint,
                    view_id: prepared.view_id.clone(),
                    window_label: prepared.window_label.clone(),
                    role: element.role.clone(),
                    name: element.name.clone(),
                    origin,
                },
            );
            id
        };
        self.emit_phase(
            prepared,
            action_id,
            "approval",
            if enter_text.is_some() {
                "browser_press"
            } else {
                "browser_click"
            },
            None,
            self.clock.now_ms(),
            emit,
        );
        let decision = rx.recv_timeout(self.limits.approval);
        {
            let mut guard = self.inner.lock();
            guard.approvals.remove(&approval_id);
            if !self.is_current(&guard, prepared) {
                return Err(fail(PAUSED));
            }
            if let Some(gid) = guard.grant_by_view.get(&prepared.view_id).cloned() {
                if let Some(grant) = guard.grants.get_mut(&gid) {
                    grant.confirming = false;
                }
            }
        }
        match decision {
            Ok(true) => self.ensure_same_epoch(prepared),
            Ok(false) => {
                self.pause_view(prepared);
                Err(fail(PAUSED))
            }
            Err(_) => {
                self.pause_view(prepared);
                Err(fail(APPROVAL_EXPIRED))
            }
        }
    }

    fn act_eval(
        &self,
        prepared: &Prepared,
        driver: &dyn PageDriver,
        payload: &Value,
        write: bool,
    ) -> Result<Value, Fail> {
        self.ensure_origin(prepared, driver)?;
        let mut payload = payload.clone();
        payload["origin"] = json!(prepared.origin);
        let script = driver::act_script(&payload);
        self.ensure_same_epoch(prepared)?;
        let value = match driver.eval(&prepared.native_label, &script) {
            Ok(value) => value,
            Err(err) if driver::eval_timed_out(&err) => {
                self.note_timeout(&prepared.view_id, write);
                return Err(fail(if write {
                    OUTCOME_UNKNOWN
                } else {
                    BRIDGE_UNAVAILABLE
                }));
            }
            Err(_) => return Err(fail(OUTCOME_UNKNOWN)),
        };
        self.invalidate_snapshot(&prepared.view_id);
        if self.ensure_origin(prepared, driver).is_err() || !value.is_object() {
            return Err(fail(OUTCOME_UNKNOWN));
        }
        if let Some(code) = value.get("code").and_then(Value::as_str) {
            return Err(fail(match code {
                "PAUSED" => {
                    self.pause_view(prepared);
                    PAUSED
                }
                "STALE_REF" => STALE_REF,
                "DOCUMENT_CHANGED" => DOCUMENT_CHANGED,
                "NOT_INTERACTABLE" => NOT_INTERACTABLE,
                "OUTCOME_UNKNOWN" => OUTCOME_UNKNOWN,
                "ACTION_DENIED" => ACTION_DENIED,
                _ => UNSUPPORTED,
            }));
        }
        if value["ok"] != true
            || ((payload["op"] == "click" || payload["op"] == "press")
                && value["dispatched"] != true)
        {
            return Err(fail(OUTCOME_UNKNOWN));
        }
        Ok(value)
    }

    fn observe(
        &self,
        prepared: &Prepared,
        driver: &dyn PageDriver,
        offset: u32,
        limit: u32,
    ) -> Result<Value, Fail> {
        let script = driver::observe_script(offset, limit, &prepared.origin);
        self.ensure_same_epoch(prepared)?;
        match driver.eval(&prepared.native_label, &script) {
            Ok(value) => {
                self.ensure_origin(prepared, driver)?;
                if !value["doc"].is_string() || !value["elements"].is_array() {
                    return Err(fail(DOCUMENT_CHANGED));
                }
                Ok(value)
            }
            Err(err) if driver::eval_timed_out(&err) => {
                self.note_timeout(&prepared.view_id, false);
                Err(fail(BRIDGE_UNAVAILABLE))
            }
            Err(_) => Err(fail(VIEW_GONE)),
        }
    }

    fn store_snapshot(
        &self,
        prepared: &Prepared,
        value: &Value,
        offset: u32,
    ) -> Result<Value, Fail> {
        let mut elements = parse_elements(value);
        let path = policy::clip_chars(
            value.get("path").and_then(|v| v.as_str()).unwrap_or("/"),
            512,
        );
        let doc = value
            .get("doc")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let truncated = value
            .get("truncated")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let text = policy::redact_text(value.get("text").and_then(|v| v.as_str()).unwrap_or(""));
        let text = policy::clip_chars(&text, 4000);
        for element in &mut elements {
            element.name = policy::clip_chars(&policy::redact_text(&element.name), 120);
            if policy::sensitive_name(&element.name, "") {
                element.sensitive = true;
                element.actionable = false;
            }
        }
        let mut guard = self.inner.lock();
        if !self.is_current(&guard, prepared) {
            return Err(fail(PAUSED));
        }
        let id = guard.nid("s");
        let next_offset = if truncated && !elements.is_empty() {
            offset.checked_add(elements.len() as u32)
        } else {
            None
        };
        let public = public_elements(&elements, prepared.level);
        guard.snapshots.insert(
            prepared.view_id.clone(),
            Snapshot {
                id: id.clone(),
                path: path.clone(),
                doc,
                elements,
                next_offset,
            },
        );
        let cursor = next_offset.map(|n| format!("{id}:{n}"));
        Ok(json!({
            "snapshotId": id,
            "path": path,
            "text": text,
            "elements": public,
            "truncated": truncated,
            "cursor": cursor,
        }))
    }

    fn lookup(
        &self,
        prepared: &Prepared,
        snapshot_id: &str,
        refer: &str,
    ) -> Result<StoredEl, Fail> {
        let guard = self.inner.lock();
        let snap = guard
            .snapshots
            .get(&prepared.view_id)
            .ok_or_else(|| fail(STALE_REF))?;
        if snap.id != snapshot_id {
            return Err(fail(STALE_REF));
        }
        snap.elements
            .iter()
            .find(|el| el.refer == refer)
            .cloned()
            .ok_or_else(|| fail(STALE_REF))
    }

    fn ensure_origin(&self, prepared: &Prepared, driver: &dyn PageDriver) -> Result<String, Fail> {
        let live = driver
            .current_url(&prepared.native_label)
            .map_err(|_| fail(VIEW_GONE))?;
        self.ensure_same_epoch(prepared)?;
        if policy::page_origin(&live).as_ref().ok() != Some(&prepared.origin) {
            let mut guard = self.inner.lock();
            if self.is_current(&guard, prepared) {
                Self::drop_grant_for_session(&mut guard, &prepared.session_id);
            }
            return Err(fail(ORIGIN_DENIED));
        }
        Ok(live)
    }

    fn ensure_same_epoch(&self, prepared: &Prepared) -> Result<(), Fail> {
        if !self.is_current(&self.inner.lock(), prepared) {
            return Err(fail(PAUSED));
        }
        Ok(())
    }

    fn is_current(&self, guard: &Inner, p: &Prepared) -> bool {
        guard.grants.get(&p.grant_id).is_some_and(|g| {
            g.level == p.level
                && g.epoch == p.epoch
                && !g.paused
                && !g.expired(self.clock.now_ms())
                && g.view_id == p.view_id
        }) && guard
            .views
            .get(&p.view_id)
            .is_some_and(|v| v.visible && !v.stuck && v.generation == p.generation)
    }

    fn epoch_of(&self, view_id: &str) -> Option<u64> {
        let guard = self.inner.lock();
        guard
            .grant_by_view
            .get(view_id)
            .and_then(|gid| guard.grants.get(gid))
            .map(|grant| grant.epoch)
    }

    fn invalidate_snapshot(&self, view_id: &str) {
        self.inner.lock().snapshots.remove(view_id);
    }

    fn pause_view(&self, prepared: &Prepared) {
        let view_id = &prepared.view_id;
        let mut guard = self.inner.lock();
        if !self.is_current(&guard, prepared) {
            return;
        }
        Self::cancel_waiters(&mut guard, view_id);
        if let Some(gid) = guard.grant_by_view.get(view_id).cloned() {
            if let Some(grant) = guard.grants.get_mut(&gid) {
                grant.paused = true;
                grant.confirming = false;
                grant.epoch = grant.epoch.wrapping_add(1);
            }
        }
    }

    fn mark_stuck(&self, view_id: &str) {
        if let Some(view) = self.inner.lock().views.get_mut(view_id) {
            view.stuck = true;
        }
    }

    fn note_timeout(&self, view_id: &str, write: bool) {
        let mut guard = self.inner.lock();
        if let Some(view) = guard.views.get_mut(view_id) {
            view.timeouts += 1;
            if write || view.timeouts >= 3 {
                view.stuck = true;
            }
        }
    }

    fn acquire(&self, view_id: &str, epoch: u64) -> Result<u64, Fail> {
        let (ticket, receiver) = {
            let mut guard = self.inner.lock();
            let slot = guard
                .slots
                .entry(view_id.to_string())
                .or_insert_with(|| Slot {
                    owner: None,
                    next_ticket: 1,
                    waiters: VecDeque::new(),
                });
            if slot.owner.is_none() {
                let ticket = slot.next_ticket;
                slot.next_ticket = slot.next_ticket.wrapping_add(1);
                slot.owner = Some(ticket);
                return Ok(ticket);
            }
            if slot.waiters.len() >= self.limits.max_waiters {
                return Err(fail(VIEW_BUSY));
            }
            let (tx, rx) = mpsc::channel();
            let id = slot.next_ticket;
            slot.next_ticket += 1;
            slot.waiters.push_back((id, tx));
            (id, rx)
        };
        match receiver.recv_timeout(self.limits.slot_wait) {
            Ok(0) => Err(fail(USER_TAKEOVER)),
            Ok(ticket) => {
                if self.epoch_of(view_id) != Some(epoch) {
                    self.release(view_id, ticket);
                    return Err(fail(PAUSED));
                }
                Ok(ticket)
            }
            Err(_) => {
                let mut guard = self.inner.lock();
                if let Some(slot) = guard.slots.get_mut(view_id) {
                    slot.waiters.retain(|(id, _)| *id != ticket);
                }
                drop(guard);
                // A release may have assigned the slot just as the timer fired.
                self.release(view_id, ticket);
                Err(fail(VIEW_BUSY))
            }
        }
    }

    fn release(&self, view_id: &str, ticket: u64) {
        let mut guard = self.inner.lock();
        let Some(slot) = guard.slots.get_mut(view_id) else {
            return;
        };
        if slot.owner != Some(ticket) {
            return;
        }
        slot.owner = None;
        while let Some((next, tx)) = slot.waiters.pop_front() {
            if tx.send(next).is_ok() {
                slot.owner = Some(next);
                break;
            }
        }
    }

    fn emit_phase(
        &self,
        prepared: &Prepared,
        action_id: &str,
        phase: &str,
        summary: &str,
        error: Option<String>,
        started: u64,
        emit: &mut dyn FnMut(Outgoing),
    ) {
        let mut guard = self.inner.lock();
        let Some(view) = guard.views.get_mut(&prepared.view_id) else {
            return;
        };
        view.seq = view.seq.wrapping_add(1);
        let event = AutomationEvent {
            view_id: prepared.view_id.clone(),
            generation: view.generation,
            seq: view.seq,
            action_id: Some(action_id.to_string()),
            phase: phase.to_string(),
            summary_key: summary.to_string(),
            elapsed_ms: self.clock.now_ms().saturating_sub(started),
            error_code: error,
        };
        let bucket = guard.events.entry(prepared.view_id.clone()).or_default();
        bucket.push_back(event.clone());
        while bucket.len() > 100 {
            bucket.pop_front();
        }
        let window_label = prepared.window_label.clone();
        drop(guard);
        emit(Outgoing {
            window_label,
            event,
        });
    }

    fn remember(guard: &mut Inner, action_id: &str, hash: &str, body: &ActionBody) {
        guard.memos.insert(
            action_id.to_string(),
            Memo {
                hash: hash.to_string(),
                body: body.clone(),
            },
        );
        guard.memo_order.push_back(action_id.to_string());
        while guard.memo_order.len() > 200 {
            if let Some(old) = guard.memo_order.pop_front() {
                guard.memos.remove(&old);
            }
        }
    }

    fn request_hash(&self, tool: &str, args: &Value) -> String {
        let mut mac = HmacSha256::new_from_slice(&self.key).expect("hmac key");
        mac.update(tool.as_bytes());
        mac.update(&[0]);
        let canonical = serde_json::to_string(&canonical_json(args)).unwrap_or_default();
        mac.update(canonical.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    fn elapsed(&self, started: u64) -> u64 {
        self.clock.now_ms().saturating_sub(started)
    }

    fn clip_result(&self, mut data: Value) -> Value {
        let raw = serde_json::to_string(&data).unwrap_or_default();
        if raw.len() <= self.limits.result_bytes {
            return data;
        }
        if let Some(text) = data.get_mut("text") {
            *text = Value::String(String::new());
        }
        if let Some(elements) = data.get_mut("elements").and_then(|v| v.as_array_mut()) {
            elements.truncate(20);
        }
        data["truncated"] = Value::Bool(true);
        if serde_json::to_vec(&data).map_or(true, |v| v.len() > self.limits.result_bytes) {
            return json!({"truncated":true,"text":"","elements":[]});
        }
        data
    }

    fn ensure_window(&self, window: &str) -> Result<(), Fail> {
        if window == "main" || window.starts_with("session-") {
            Ok(())
        } else {
            Err(fail(ACTION_DENIED))
        }
    }

    fn destroy_view(guard: &mut Inner, view_id: &str) {
        Self::remove_window(guard, view_id);
        if let Some(view) = guard.views.remove(view_id) {
            guard.by_label.remove(&view.native_label);
            guard.by_tab.remove(&view.tab_id);
        }
        if let Some(sid) = guard
            .grant_by_view
            .get(view_id)
            .and_then(|id| guard.grants.get(id))
            .map(|g| g.session_id.clone())
        {
            Self::drop_grant_for_session(guard, &sid);
        }
        Self::cancel_waiters(guard, view_id);
        guard.snapshots.remove(view_id);
        guard.slots.remove(view_id);
        guard.events.remove(view_id);
    }

    fn drop_grant_for_session(guard: &mut Inner, session_id: &str) {
        if let Some(gid) = guard.grant_by_session.remove(session_id) {
            if let Some(grant) = guard.grants.remove(&gid) {
                guard.grant_by_view.retain(|_, id| id != &gid);
                Self::cancel_waiters(guard, &grant.view_id);
                let prefix = format!("{gid}:");
                guard.memos.retain(|k, _| !k.starts_with(&prefix));
                guard.memo_order.retain(|k| !k.starts_with(&prefix));
            }
        }
    }

    fn cancel_waiters(guard: &mut Inner, view_id: &str) {
        guard.snapshots.remove(view_id);
        guard.approvals.retain(|_, p| p.view_id != view_id);
        if let Some(slot) = guard.slots.get_mut(view_id) {
            for (_, waiter) in slot.waiters.drain(..) {
                let _ = waiter.send(0);
            }
        }
    }
}

struct Prepared {
    level: Level,
    grant_id: String,
    view_id: String,
    generation: u64,
    window_label: String,
    native_label: String,
    origin: String,
    epoch: u64,
    session_id: String,
}

fn mode_of(grant: Option<&Grant>, now: u64) -> Mode {
    let Some(grant) = grant else {
        return Mode::Manual;
    };
    if grant.expired(now) {
        return Mode::Manual;
    }
    if grant.paused {
        return Mode::Paused;
    }
    if grant.confirming {
        return Mode::Confirming;
    }
    grant.level.mode()
}

fn native_label(tab_id: &str) -> Result<String, Fail> {
    let id = tab_id.trim();
    if id.is_empty()
        || id.len() > 48
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        || id.contains("tabularis")
    {
        return Err(fail(VIEW_GONE));
    }
    Ok(format!("resource-browser-{id}"))
}

fn valid_action_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

fn terminal_input(url: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    ["ssh", "terminal", "终端", "終端", "广播", "廣播"]
        .iter()
        .any(|s| name.contains(s))
        || url::Url::parse(url).ok().is_some_and(|u| {
            u.path().split('/').any(|part| {
                ["luna", "terminal", "webssh"]
                    .iter()
                    .any(|v| part.eq_ignore_ascii_case(v))
            })
        })
}

fn known_tool(tool: &str) -> bool {
    matches!(
        tool,
        "browser_status"
            | "browser_snapshot"
            | "browser_wait"
            | "browser_navigate"
            | "browser_fill"
            | "browser_click"
            | "browser_press"
            | "browser_select"
            | "browser_scroll"
    )
}

pub(crate) fn current_policy(origin: &str) -> Option<policy::SitePolicy> {
    let settings = crate::store::load_settings();
    if !settings.browser_automation_enabled {
        return None;
    }
    // Keep the host session API off limits, including aliases for its loopback address.
    if let Some(endpoint) = crate::session_api::read_endpoint_file() {
        let internal = url::Url::parse(&endpoint.url).ok()?.port_or_known_default();
        if internal.is_some() && internal == url::Url::parse(origin).ok()?.port_or_known_default() {
            return None;
        }
    }
    Some(settings.browser_automation_policy)
}

fn feature_enabled() -> bool {
    crate::store::load_settings().browser_automation_enabled
}

pub fn platform_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.bytes()
        .zip(right.bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().cloned().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(child) = map.get(&key) {
                    out.insert(key, canonical_json(child));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical_json).collect()),
        other => other.clone(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawObserve {
    #[serde(default)]
    path: String,
    #[serde(default)]
    doc: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    elements: Vec<RawEl>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawEl {
    #[serde(rename = "nodeId", default)]
    node_id: u64,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    sensitive: bool,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    commit: bool,
    #[serde(default)]
    nth: u32,
    #[serde(rename = "matchCount", default)]
    match_count: u32,
    #[serde(rename = "optionIndex", default)]
    option_index: Option<u32>,
}

fn parse_elements(value: &Value) -> Vec<StoredEl> {
    let raw: RawObserve = match serde_json::from_value(value.clone()) {
        Ok(raw) => raw,
        Err(_) => return Vec::new(),
    };
    let _ = (raw.path, raw.doc, raw.text, raw.truncated);
    raw.elements
        .into_iter()
        .take(80)
        .enumerate()
        .map(|(index, el)| {
            let actionable = !el.sensitive
                && !el.disabled
                && matches!(
                    el.role.as_str(),
                    "link" | "button" | "textbox" | "checkbox" | "radio" | "combobox" | "option"
                );
            StoredEl {
                node_id: el.node_id,
                refer: format!("e{}", index + 1),
                tag: policy::clip_chars(&el.tag, 32),
                role: policy::clip_chars(&el.role, 32),
                name: el.name,
                nth: el.nth,
                match_count: el.match_count,
                sensitive: el.sensitive,
                actionable,
                requires_approval: el.commit || el.role == "button" || el.role == "link",
                disabled: el.disabled,
                required: el.required,
                option_index: el.option_index,
            }
        })
        .collect()
}

fn public_elements(elements: &[StoredEl], level: Level) -> Vec<Value> {
    elements
        .iter()
        .map(|el| {
            json!({
                "ref": el.refer,
                "role": el.role,
                "name": el.name,
                "required": el.required,
                "disabled": el.disabled,
                "sensitive": el.sensitive,
                "actionable": el.actionable,
                "requiresApproval": level != Level::Trusted && el.requires_approval,
            })
        })
        .collect()
}

fn validate_condition(condition: &Condition) -> Result<(), Fail> {
    match condition.kind.as_str() {
        "text_visible" => {
            if condition.text.trim().is_empty() || condition.text.len() > 200 {
                return Err(fail(ACTION_DENIED));
            }
        }
        "path_equals" => {
            if !condition.path.starts_with('/') || condition.path.len() > 512 {
                return Err(fail(ACTION_DENIED));
            }
        }
        "element_visible" | "element_absent" => {
            if condition.role.trim().is_empty() || condition.name.trim().is_empty() {
                return Err(fail(ACTION_DENIED));
            }
        }
        _ => return Err(fail(UNSUPPORTED)),
    }
    Ok(())
}

fn condition_met(condition: &Condition, observed: &Value) -> bool {
    let path = observed.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let text = observed.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let elements = parse_elements(observed);
    match condition.kind.as_str() {
        "text_visible" => !condition.text.is_empty() && text.contains(&condition.text),
        "path_equals" => path == condition.path,
        "element_visible" => elements
            .iter()
            .any(|el| el.role == condition.role && el.name == condition.name),
        "element_absent" => {
            observed["incomplete"] != true
                && observed["truncated"] != true
                && !elements
                    .iter()
                    .any(|el| el.role == condition.role && el.name == condition.name)
        }
        _ => false,
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SnapshotArgs {
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WaitArgs {
    condition: Condition,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Condition {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    path: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NavigateArgs {
    path: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct FillArgs {
    snapshot_id: String,
    #[serde(rename = "ref")]
    refer: String,
    text: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PressArgs {
    snapshot_id: String,
    #[serde(rename = "ref")]
    refer: String,
    key: String,
    expected_text: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ClickArgs {
    snapshot_id: String,
    #[serde(rename = "ref")]
    refer: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SelectArgs {
    snapshot_id: String,
    #[serde(rename = "ref")]
    refer: String,
    #[serde(rename = "optionRef")]
    option_ref: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ScrollArgs {
    direction: String,
    screens: u32,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::browser_automation::driver::FakeDriver;

    fn page() -> Value {
        json!({
            "path": "/",
            "doc": "d1",
            "text": "Hello",
            "elements": [
                { "tag": "button", "role": "button", "name": "Sign in", "nth": 0, "matchCount": 1 },
                { "tag": "input", "role": "textbox", "name": "Email", "nth": 0, "matchCount": 1 },
                { "tag": "input", "role": "textbox", "name": "Password", "sensitive": true, "nth": 0, "matchCount": 1 }
            ]
        })
    }

    fn request(id: &str, tool: &str, args: Value) -> ActionRequest {
        ActionRequest {
            v: 1,
            action_id: id.to_string(),
            tool: tool.to_string(),
            args,
        }
    }

    fn harness() -> (Automation, FakeDriver, String) {
        harness_with_mode("interact")
    }

    fn harness_with_mode(mode: &str) -> (Automation, FakeDriver, String) {
        let auto = Automation::new(Limits::test());
        let driver = FakeDriver::new("http://127.0.0.1:5173/", page());
        auto.attach("main", "tab1", 1).unwrap();
        let token = auto.issue_connection("sess-a", "proj");
        auto.bind_grant(
            "main",
            "tab1",
            "sess-a",
            "proj",
            "Chat A",
            mode,
            "http://127.0.0.1:5173",
            |_| Some(Default::default()),
            &driver,
        )
        .unwrap();
        (auto, driver, token)
    }

    fn run(auto: &Automation, token: &str, driver: &FakeDriver, req: ActionRequest) -> ActionBody {
        auto.execute(token, req, driver, &mut |_| {})
    }

    #[test]
    fn remote_grants_obey_site_ceiling_and_are_revoked_on_policy_change() {
        let auto = Automation::new(Limits::test());
        let origin = "https://qa.example.org";
        let driver = FakeDriver::new("https://qa.example.org/start", page());
        auto.attach("main", "tab1", 1).unwrap();
        let token = auto.issue_connection("sess-a", "proj");
        let grant = |mode: &str, policy: policy::SitePolicy| {
            auto.bind_grant(
                "main",
                "tab1",
                "sess-a",
                "proj",
                "Chat",
                mode,
                origin,
                |_| Some(policy),
                &driver,
            )
        };
        assert_eq!(
            grant("read", Default::default()).unwrap_err().code,
            ORIGIN_DENIED
        );
        let rules: policy::SitePolicy = serde_json::from_str(
            r#"{"scope":"trusted","sites":[{"pattern":"*.example.org","access":"read"}]}"#,
        )
        .unwrap();
        assert_eq!(
            grant("interact", rules.clone()).unwrap_err().code,
            ACTION_DENIED
        );
        assert_eq!(
            grant("trusted", rules.clone()).unwrap_err().code,
            ACTION_DENIED
        );
        grant("read", rules.clone()).unwrap();
        assert_eq!(auto.state("main", "tab1").mode, Mode::ReadOnly);
        auto.revoke_grants();
        assert!(!auto.state("main", "tab1").bound);
        assert!(auto.token_known(&token));
        grant("read", rules).unwrap();
        assert!(auto.allow_navigation("resource-browser-tab1", Some("https://qa.example.org/path")));
        assert!(!auto.allow_navigation("resource-browser-tab1", Some("https://other.example.org")));
        assert!(!auto.state("main", "tab1").bound);
    }

    #[test]
    fn approved_windows_are_scoped_and_switches_invalidate_refs() {
        let (auto, driver, token) = harness_with_mode("trustedWindows");
        let origin = "http://127.0.0.1:5173";
        let call = |action, tool, args| run(&auto, &token, &driver, request(action, tool, args));
        let root = auto.state("main", "tab1").view_id.unwrap();
        let parent = auto
            .prepare(&token, "sess-a", "proj", "browser_snapshot")
            .unwrap();
        auto.register_popup("main", "tab1", "native_1", origin)
            .unwrap();
        let id = auto.state("main", "native_1").view_id.unwrap();
        let args = json!({"windowId":id});
        assert_eq!(
            call("early", "browser_switch_window", args.clone())
                .code
                .as_deref(),
            Some(ACTION_DENIED)
        );
        auto.popup_loaded("native_1", "about:blank");
        assert!(!auto.state("main", "native_1").bound);
        auto.popup_loaded("native_1", origin);
        let rows = call("list", "browser_windows", json!({})).data.unwrap();
        assert_eq!(rows["windows"].as_array().unwrap().len(), 2);
        assert_eq!(rows["activeWindow"], root);
        assert_eq!(
            call("find", "browser_wait_window", args.clone())
                .data
                .unwrap()["parentId"],
            root
        );
        assert_eq!(
            call("wrong", "browser_snapshot", args.clone())
                .code
                .as_deref(),
            Some(VIEW_GONE)
        );
        assert_eq!(
            call("switch", "browser_switch_window", args.clone()).status,
            "ok"
        );
        assert!(auto.ensure_same_epoch(&parent).is_err());
        assert_eq!(call("read", "browser_snapshot", args.clone()).status, "ok");
        assert_eq!(
            call("target", "browser_window_status", json!({}))
                .data
                .unwrap()["windowId"],
            id
        );
        assert_eq!(
            call("deny", "browser_close_window", json!({"windowId":root}))
                .code
                .as_deref(),
            Some(ACTION_DENIED)
        );
        assert_eq!(
            call("close", "browser_close_window", args.clone()).status,
            "ok"
        );
        auto.popup_destroyed("native_1");
        assert_eq!(
            call("back", "browser_status", json!({})).data.unwrap()["windowId"],
            root
        );
        assert_eq!(
            call("stale", "browser_switch_window", args).code.as_deref(),
            Some(ACTION_DENIED)
        );
    }

    #[test]
    fn popup_grants_are_opt_in_and_cannot_leak_across_chats_or_redirects() {
        let origin = "http://127.0.0.1:5173";
        for mode in ["trusted", "trustedPopups", "trustedAll"] {
            let (auto, driver, token) = harness_with_mode(mode);
            auto.register_popup("main", "tab1", "native_a", origin)
                .unwrap();
            auto.popup_loaded("native_a", origin);
            assert_eq!(auto.state("main", "native_a").bound, mode == "trustedAll");
            auto.register_popup("main", "tab1", "native_b", origin)
                .unwrap();
            assert!(
                auto.allow_navigation("resource-browser-native_b", Some("https://other.example/"))
            );
            auto.popup_loaded("native_b", origin);
            assert!(!auto.state("main", "native_b").bound);
            let other = auto.issue_connection("sess-b", "proj");
            assert_eq!(
                run(
                    &auto,
                    &other,
                    &driver,
                    request("list", "browser_windows", json!({}))
                )
                .code
                .as_deref(),
                Some(NOT_BOUND)
            );
            let view = auto.state("main", "tab1");
            auto.set_visible(
                "main",
                view.view_id.as_deref().unwrap(),
                view.generation,
                false,
            )
            .unwrap();
            assert_eq!(
                run(
                    &auto,
                    &token,
                    &driver,
                    request("hidden", "browser_windows", json!({}))
                )
                .code
                .as_deref(),
                Some(PAUSED)
            );
            auto.release_page("sess-a");
            assert!(!auto.state("main", "native_a").bound);
        }
    }

    #[test]
    fn explicit_native_grant_replaces_original_and_ends_with_opener() {
        let (auto, driver, token) = harness();
        let origin = "http://127.0.0.1:5173";
        auto.register_popup("main", "tab1", "native_test", origin)
            .unwrap();
        auto.popup_loaded("native_test", origin);
        let grant = auto
            .bind_grant(
                "main",
                "native_test",
                "sess-a",
                "proj",
                "Chat A",
                "read",
                origin,
                |_| Some(Default::default()),
                &driver,
            )
            .unwrap();
        assert!(!auto.state("main", "tab1").bound);
        assert_eq!(
            run(
                &auto,
                &token,
                &driver,
                request(
                    "close",
                    "browser_close_window",
                    json!({"windowId":grant.view_id})
                )
            )
            .code
            .as_deref(),
            Some(ACTION_DENIED)
        );
        let root = auto.state("main", "tab1");
        auto.detach("main", root.view_id.as_deref().unwrap(), root.generation)
            .unwrap();
        assert!(!auto.state("main", "native_test").bound);
    }

    #[test]
    fn native_popup_preserves_origin_checks_and_never_reserves_trust() {
        let label = "resource-browser-tab1";
        let origin = "http://127.0.0.1:5173";
        for mode in ["read", "interact", "trusted", "trustedPopups"] {
            let (auto, _, _) = harness_with_mode(mode);
            assert!(auto.allow_native_popup(label, origin));
            assert!(!auto.allow_native_popup(label, "http://127.0.0.1:5174"));
            assert!(!auto.allow_native_popup(label, "https://other.example:443"));
            assert!(auto.state("main", "tab1").bound);
            // A subsequent ordinary popup still has the first transfer slot.
            assert_eq!(
                auto.popup_request(label, origin, "popup_1").1,
                mode == "trustedPopups"
            );
            auto.release_page("sess-a");
            assert!(auto.allow_native_popup(label, "https://other.example:443"));
        }
    }

    #[test]
    fn popup_transfer_requires_opt_in_exact_child_same_origin_and_hidden_owner() {
        for mode in ["read", "interact", "trusted", "trustedPopups"] {
            let (auto, driver, _) = harness_with_mode(mode);
            let origin = "http://127.0.0.1:5173";
            let parent = auto.state("main", "tab1");
            let label = "resource-browser-tab1";
            let follow = mode == "trustedPopups";
            assert_eq!(
                auto.popup_request(label, "https://other.example", "popup_x"),
                (true, false)
            );
            assert_eq!(
                auto.popup_request(label, origin, "popup_1"),
                (false, follow)
            );
            auto.attach("main", "popup_1", 2).unwrap();
            auto.attach("main", "popup_2", 3).unwrap();
            let bind = |tab, mode| {
                auto.bind_grant(
                    "main",
                    tab,
                    "sess-a",
                    "proj",
                    "Chat A",
                    mode,
                    origin,
                    |_| Some(Default::default()),
                    &driver,
                )
            };
            assert_eq!(bind("popup_1", "inheritPopup").unwrap_err().code, VIEW_BUSY);
            auto.set_visible("main", &parent.view_id.unwrap(), parent.generation, false)
                .unwrap();
            assert_eq!(
                bind("popup_2", "inheritPopup").unwrap_err().code,
                ACTION_DENIED
            );
            if follow {
                assert_eq!(bind("popup_1", "inheritPopup").unwrap().mode, Mode::Trusted);
            } else {
                assert_eq!(
                    bind("popup_1", "inheritPopup").unwrap_err().code,
                    ACTION_DENIED
                );
                bind("popup_1", "read").unwrap();
            }
            assert!(!auto.state("main", "tab1").bound);
            assert!(auto.state("main", "popup_1").bound);
            assert!(bind("popup_1", "inheritPopup").is_err());
        }
    }

    #[test]
    fn abandoned_popup_does_not_hold_the_next_transfer() {
        let (auto, _, _) = harness_with_mode("trustedPopups");
        let request =
            |child| auto.popup_request("resource-browser-tab1", "http://127.0.0.1:5173", child);
        assert!(request("popup_1").1);
        assert!(!request("popup_2").1);
        auto.advance_clock(30_001);
        assert!(request("popup_3").1);
    }

    #[test]
    fn popup_redirect_or_takeover_invalidates_handoff() {
        for redirect in [false, true] {
            let (auto, driver, _) = harness_with_mode("trustedPopups");
            let origin = "http://127.0.0.1:5173";
            let parent = auto.state("main", "tab1");
            let id = parent.view_id.unwrap();
            assert!(
                auto.popup_request("resource-browser-tab1", origin, "popup_1")
                    .1
            );
            auto.set_visible("main", &id, parent.generation, false)
                .unwrap();
            if redirect {
                auto.allow_navigation("resource-browser-popup_1", Some("https://other.example"));
            } else {
                auto.control("main", &id, parent.generation, "takeover")
                    .unwrap();
            }
            auto.attach("main", "popup_1", 2).unwrap();
            assert_eq!(
                auto.bind_grant(
                    "main",
                    "popup_1",
                    "sess-a",
                    "proj",
                    "Chat A",
                    "inheritPopup",
                    origin,
                    |_| Some(Default::default()),
                    &driver
                )
                .unwrap_err()
                .code,
                ACTION_DENIED
            );
        }
    }

    #[test]
    fn another_session_cannot_take_the_same_page() {
        let (auto, driver, _) = harness();
        let err = auto
            .bind_grant(
                "main",
                "tab1",
                "sess-b",
                "proj",
                "Chat B",
                "read",
                "http://127.0.0.1:5173",
                |_| Some(Default::default()),
                &driver,
            )
            .unwrap_err();
        assert_eq!(err.code, VIEW_BUSY);
    }

    #[test]
    fn remount_drops_the_grant_and_a_stale_attach_is_ignored() {
        let (auto, _, _) = harness();
        let again = auto.attach("main", "tab1", 2).unwrap();
        assert!(!again.ignored);
        let state = auto.state("main", "tab1");
        assert!(!state.bound);
        assert_eq!(state.mode, Mode::Manual);
        let stale = auto.attach("main", "tab1", 1).unwrap();
        assert!(stale.ignored);
        assert_eq!(stale.generation, again.generation);
    }

    #[test]
    fn the_same_action_replays_and_a_different_payload_is_rejected() {
        let (auto, driver, token) = harness();
        let first = run(
            &auto,
            &token,
            &driver,
            request("snap-1", "browser_snapshot", json!({})),
        );
        assert_eq!(first.status, "ok");
        let first_id = first.data.unwrap()["snapshotId"].clone();
        let again = run(
            &auto,
            &token,
            &driver,
            request("snap-1", "browser_snapshot", json!({})),
        );
        assert_eq!(again.data.unwrap()["snapshotId"], first_id);
        assert_eq!(driver.evals(), 1);
        let changed = run(
            &auto,
            &token,
            &driver,
            request("snap-1", "browser_snapshot", json!({ "limit": 1 })),
        );
        assert_eq!(changed.code.as_deref(), Some(ACTION_DENIED));
    }

    #[test]
    fn trust_skips_only_click_approvals_and_survives_turns() {
        let (auto, driver, token) = harness_with_mode("trusted");
        driver.set_act(json!({"ok":true,"dispatched":true}));
        let state = auto.state("main", "tab1");
        assert_eq!(state.mode, Mode::Trusted);
        assert!(state.can_pause && state.can_takeover && state.expires_at_ms.is_none());
        for turn in 0..2 {
            let shot = run(
                &auto,
                &token,
                &driver,
                request(&format!("shot-{turn}"), "browser_snapshot", json!({})),
            )
            .data
            .unwrap();
            assert_eq!(shot["elements"][0]["requiresApproval"], false);
            let args = json!({"snapshotId":shot["snapshotId"], "ref":"e1"});
            let before = driver.evals();
            let result = auto.execute(
                &token,
                request(&format!("click-{turn}"), "browser_click", args),
                &driver,
                &mut |event| assert_ne!(event.event.phase, "approval"),
            );
            assert_eq!(result.status, "ok", "{:?}", result.code);
            assert_eq!(driver.evals(), before + 1);
            let old = auto
                .prepare(&token, "sess-a", "proj", "browser_click")
                .unwrap();
            auto.end_turn("sess-a");
            assert!(auto.ensure_same_epoch(&old).is_err());
            auto.advance_clock(700_000);
        }
        assert!(!auto.allow_navigation("resource-browser-tab1", Some("https://example.org/")));
        assert!(!auto.state("main", "tab1").bound);
    }

    #[test]
    fn trust_still_blocks_secrets_and_cannot_resume_as_trusted() {
        let (auto, driver, token) = harness_with_mode("trusted");
        let shot = run(
            &auto,
            &token,
            &driver,
            request("snap", "browser_snapshot", json!({})),
        )
        .data
        .unwrap();
        let secret = run(
            &auto,
            &token,
            &driver,
            request(
                "secret",
                "browser_click",
                json!({"snapshotId":shot["snapshotId"],"ref":"e3"}),
            ),
        );
        assert_eq!(secret.code.as_deref(), Some(ACTION_DENIED));
        let state = auto.state("main", "tab1");
        let view = state.view_id.unwrap();
        auto.set_visible("main", &view, state.generation, false)
            .unwrap();
        assert_eq!(auto.state("main", "tab1").mode, Mode::Paused);
        auto.set_visible("main", &view, state.generation, true)
            .unwrap();
        let resumed = auto
            .control("main", &view, state.generation, "resumeReadOnly")
            .unwrap();
        assert_eq!(resumed.mode, Mode::ReadOnly);
        assert!(resumed.expires_at_ms.is_some());
        assert!(auto
            .prepare(&token, "sess-a", "proj", "browser_click")
            .is_err());
    }

    #[test]
    fn an_unanswered_click_expires_and_is_not_sent_twice() {
        let (auto, driver, token) = harness();
        let shot = run(
            &auto,
            &token,
            &driver,
            request("snap-2", "browser_snapshot", json!({})),
        );
        let id = shot.data.unwrap()["snapshotId"]
            .as_str()
            .unwrap()
            .to_string();
        let before = driver.evals();
        let click = run(
            &auto,
            &token,
            &driver,
            request(
                "click-1",
                "browser_click",
                json!({ "snapshotId": id, "ref": "e1" }),
            ),
        );
        assert_eq!(click.code.as_deref(), Some(APPROVAL_EXPIRED));
        assert_eq!(driver.evals(), before);
    }

    #[test]
    fn fill_invalidates_the_snapshot_and_never_echoes_the_text() {
        let (auto, driver, token) = harness();
        let shot = run(
            &auto,
            &token,
            &driver,
            request("snap-3", "browser_snapshot", json!({})),
        );
        let id = shot.data.unwrap()["snapshotId"]
            .as_str()
            .unwrap()
            .to_string();
        let filled = run(
            &auto,
            &token,
            &driver,
            request(
                "fill-1",
                "browser_fill",
                json!({ "snapshotId": id, "ref": "e2", "text": "hello-token" }),
            ),
        );
        assert_eq!(filled.status, "ok");
        let dumped = serde_json::to_string(&filled).unwrap();
        assert!(!dumped.contains("hello-token"));
        let stale = run(
            &auto,
            &token,
            &driver,
            request(
                "fill-2",
                "browser_fill",
                json!({ "snapshotId": id, "ref": "e2", "text": "again" }),
            ),
        );
        assert_eq!(stale.code.as_deref(), Some(STALE_REF));
    }

    #[test]
    fn a_password_field_is_not_filled() {
        let (auto, driver, token) = harness();
        let shot = run(
            &auto,
            &token,
            &driver,
            request("snap-4", "browser_snapshot", json!({})),
        );
        let id = shot.data.unwrap()["snapshotId"]
            .as_str()
            .unwrap()
            .to_string();
        let before = driver.evals();
        let denied = run(
            &auto,
            &token,
            &driver,
            request(
                "fill-3",
                "browser_fill",
                json!({ "snapshotId": id, "ref": "e3", "text": "secret" }),
            ),
        );
        assert_eq!(denied.code.as_deref(), Some(ACTION_DENIED));
        assert_eq!(driver.evals(), before);
        assert!(!serde_json::to_string(&denied).unwrap().contains("secret"));
    }

    #[test]
    fn leaving_the_origin_revokes_the_chat() {
        let (auto, driver, token) = harness();
        driver.set_url("https://example.com/");
        let denied = run(
            &auto,
            &token,
            &driver,
            request("snap-5", "browser_snapshot", json!({})),
        );
        assert_eq!(denied.code.as_deref(), Some(ORIGIN_DENIED));
        let status = run(
            &auto,
            &token,
            &driver,
            request("status-1", "browser_status", json!({})),
        );
        assert_eq!(status.data.unwrap()["state"], "unbound");
    }

    #[test]
    fn a_grant_expires_on_the_test_clock() {
        let (auto, driver, token) = harness();
        auto.advance_clock(700_000);
        let expired = run(
            &auto,
            &token,
            &driver,
            request("snap-6", "browser_snapshot", json!({})),
        );
        assert_eq!(expired.code.as_deref(), Some(GRANT_EXPIRED));
    }

    #[test]
    fn an_unknown_wait_is_rejected_before_it_sleeps() {
        let (auto, driver, token) = harness();
        let started = std::time::Instant::now();
        let denied = run(
            &auto,
            &token,
            &driver,
            request(
                "wait-1",
                "browser_wait",
                json!({ "condition": { "type": "network_idle" } }),
            ),
        );
        assert_eq!(denied.code.as_deref(), Some(UNSUPPORTED));
        assert!(started.elapsed() < Duration::from_millis(150));
    }

    #[test]
    fn oversized_page_text_is_clipped() {
        let auto = Automation::new(Limits {
            result_bytes: 160,
            ..Limits::test()
        });
        let mut observed = page();
        observed["text"] = Value::String("x".repeat(3000));
        let driver = FakeDriver::new("http://127.0.0.1:5173/", observed);
        auto.attach("main", "tab1", 1).unwrap();
        let token = auto.issue_connection("sess-a", "proj");
        auto.bind_grant(
            "main",
            "tab1",
            "sess-a",
            "proj",
            "Chat A",
            "read",
            "http://127.0.0.1:5173",
            |_| Some(Default::default()),
            &driver,
        )
        .unwrap();
        let shot = run(
            &auto,
            &token,
            &driver,
            request("snap-big", "browser_snapshot", json!({})),
        );
        let data = shot.data.unwrap();
        assert_eq!(data["truncated"], true);
        assert_eq!(data["text"].as_str().unwrap(), "");
    }

    #[test]
    fn cached_read_cannot_cross_sessions_or_survive_turn_end() {
        let (auto, driver, token) = harness();
        let snapshot = || request("shared", "browser_snapshot", json!({}));
        assert_eq!(run(&auto, &token, &driver, snapshot()).status, "ok");
        let other = auto.issue_connection("sess-b", "proj");
        assert_eq!(
            run(&auto, &other, &driver, snapshot()).code.as_deref(),
            Some(NOT_BOUND)
        );
        auto.end_turn("sess-a");
        assert_eq!(
            run(&auto, &token, &driver, snapshot()).code.as_deref(),
            Some(NOT_BOUND)
        );
    }

    #[test]
    fn queued_work_cannot_follow_a_new_grant_or_origin() {
        let (auto, driver, token) = harness();
        let p = auto
            .prepare(&token, "sess-a", "proj", "browser_scroll")
            .unwrap();
        auto.control("main", &p.view_id, p.generation, "takeover")
            .unwrap();
        auto.bind_grant(
            "main",
            "tab1",
            "sess-a",
            "proj",
            "Chat",
            "interact",
            &p.origin,
            |_| Some(Default::default()),
            &driver,
        )
        .unwrap();
        assert!(auto.ensure_same_epoch(&p).is_err());
        assert!(!auto.allow_navigation(&p.native_label, None));
        assert!(!auto.allow_navigation(&p.native_label, Some("http://localhost:90/")));
        assert!(!auto.state("main", "tab1").bound);
        assert!(auto.allow_navigation(&p.native_label, None));
    }

    #[test]
    fn next_page_has_its_own_actionable_refs() {
        let (auto, driver, token) = harness();
        let mut first = page();
        first["elements"] = json!([first["elements"][0]]);
        first["truncated"] = json!(true);
        driver.set_observe(first);
        let one = run(
            &auto,
            &token,
            &driver,
            request("one", "browser_snapshot", json!({"limit":1})),
        )
        .data
        .unwrap();
        assert!(one["cursor"].as_str().unwrap().ends_with(":1"));
        driver.set_observe(page());
        let two = run(
            &auto,
            &token,
            &driver,
            request("two", "browser_snapshot", json!({"cursor":one["cursor"]})),
        )
        .data
        .unwrap();
        assert_ne!(one["snapshotId"], two["snapshotId"]);
        assert_eq!(
            run(
                &auto,
                &token,
                &driver,
                request(
                    "fill",
                    "browser_fill",
                    json!({"snapshotId":two["snapshotId"],"ref":"e2","text":"x"})
                )
            )
            .status,
            "ok"
        );
    }

    #[test]
    fn scroll_rejects_an_empty_native_result() {
        let (auto, driver, token) = harness();
        driver.set_act(Value::Null);
        let scroll = || {
            request(
                "once",
                "browser_scroll",
                json!({"direction":"down","screens":1}),
            )
        };
        for _ in 0..2 {
            assert_eq!(
                run(&auto, &token, &driver, scroll()).code.as_deref(),
                Some(OUTCOME_UNKNOWN)
            );
        }
        assert_eq!(driver.evals(), 1);
    }

    #[test]
    fn enter_approval_is_bound_to_the_field_and_terminal_broadcasts_always_ask() {
        for (mode, url, name, ask) in [
            ("trusted", "/", "Search", false),
            ("interact", "/", "Search", true),
            ("trusted", "/luna/", "Input", true),
            ("trusted", "/", "发送文本到所有ssh终端", true),
        ] {
            let (auto, driver, token) = harness_with_mode(mode);
            driver.set_url(&format!("http://127.0.0.1:5173{url}"));
            let mut observed = page();
            observed["elements"][1]["name"] = json!(name);
            observed["path"] = json!(url);
            driver.set_observe(observed);
            let snap = run(
                &auto,
                &token,
                &driver,
                request("snap", "browser_snapshot", json!({})),
            );
            let id = snap.data.unwrap()["snapshotId"].clone();
            let args =
                json!({"snapshotId":id,"ref":"e2","key":"Enter","expectedText":"demo-value"});
            let mut prompted = false;
            let result = auto.execute(
                &token,
                request("press", "browser_press", args.clone()),
                &driver,
                &mut |out| {
                    if out.event.phase == "approval" {
                        prompted = true;
                        let p = auto.state("main", "tab1").approval.unwrap();
                        assert_eq!(p.enter_text.as_deref(), Some("demo-value"));
                        assert_eq!(p.terminal, mode == "trusted");
                        auto.decide("main", &p.approval_id, true).unwrap();
                    }
                },
            );
            assert_eq!(prompted, ask);
            assert_eq!(result.status, "ok");
            assert!(!serde_json::to_string(&result)
                .unwrap()
                .contains("demo-value"));
            assert_eq!(result.data.unwrap()["submissionVerified"], false);
            assert_eq!(
                run(
                    &auto,
                    &token,
                    &driver,
                    request("again", "browser_press", args)
                )
                .code
                .as_deref(),
                Some(STALE_REF)
            );
            assert_eq!(driver.evals(), 2);
        }
    }

    #[test]
    fn enter_rejects_bad_keys_sensitive_fields_readonly_and_denial() {
        for mode in ["read", "interact"] {
            let (auto, driver, token) = harness_with_mode(mode);
            let snap = run(
                &auto,
                &token,
                &driver,
                request("snap", "browser_snapshot", json!({})),
            );
            let id = snap.data.unwrap()["snapshotId"].clone();
            let args = |key, text, reference| json!({"snapshotId":id,"ref":reference,"key":key,"expectedText":text});
            for (n, invalid) in [
                args("Tab", "ok", "e2"),
                args("Enter", "a\nb", "e2"),
                args("Enter", "a", "e3"),
                args("Enter", "a", "e1"),
            ]
            .into_iter()
            .enumerate()
            {
                assert_eq!(
                    run(
                        &auto,
                        &token,
                        &driver,
                        request(&format!("bad{n}"), "browser_press", invalid)
                    )
                    .code
                    .as_deref(),
                    Some(ACTION_DENIED)
                );
            }
            let denied = auto.execute(
                &token,
                request("deny", "browser_press", args("Enter", "demo", "e2")),
                &driver,
                &mut |out| {
                    if out.event.phase == "approval" {
                        assert_eq!(mode, "interact");
                        let p = auto.state("main", "tab1").approval.unwrap();
                        auto.decide("main", &p.approval_id, false).unwrap();
                    }
                },
            );
            assert_ne!(denied.status, "ok");
            assert_eq!(driver.evals(), 1);
        }
    }

    #[test]
    fn pause_during_confirmation_cancels_immediately_and_never_dispatches() {
        let (auto, driver, token) = harness();
        let shot = run(
            &auto,
            &token,
            &driver,
            request("s", "browser_snapshot", json!({})),
        );
        let sid = shot.data.unwrap()["snapshotId"].clone();
        let before = driver.evals();
        let result = auto.execute(
            &token,
            request("c", "browser_click", json!({"snapshotId":sid,"ref":"e1"})),
            &driver,
            &mut |out| {
                if out.event.phase == "approval" {
                    auto.set_visible("main", &out.event.view_id, out.event.generation, false)
                        .unwrap();
                }
            },
        );
        assert_eq!(result.code.as_deref(), Some(PAUSED));
        let state = auto.state("main", "tab1");
        assert!(state.approval.is_none());
        assert_eq!(state.mode, Mode::Paused);
        assert_eq!(driver.evals(), before);
    }

    #[test]
    fn approval_with_new_location_cannot_dispatch() {
        let (auto, driver, token) = harness();
        let shot = run(
            &auto,
            &token,
            &driver,
            request("s", "browser_snapshot", json!({})),
        );
        let sid = shot.data.unwrap()["snapshotId"].clone();
        let before = driver.evals();
        let result = auto.execute(
            &token,
            request("c", "browser_click", json!({"snapshotId":sid,"ref":"e1"})),
            &driver,
            &mut |out| {
                if out.event.phase == "approval" {
                    let prompt = auto.state("main", "tab1").approval.unwrap();
                    driver.set_url("http://localhost:5174/");
                    auto.decide("main", &prompt.approval_id, true).unwrap();
                }
            },
        );
        assert_eq!(result.code.as_deref(), Some(ORIGIN_DENIED));
        assert_eq!(driver.evals(), before);
    }

    #[test]
    fn a_foreign_window_cannot_attach() {
        let auto = Automation::new(Limits::test());
        assert_eq!(
            auto.attach("pet", "tab1", 1).unwrap_err().code,
            ACTION_DENIED
        );
    }
}
