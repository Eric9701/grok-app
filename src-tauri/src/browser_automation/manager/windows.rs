//! Native popup targets share one grant and one active action queue at a time.
use super::*;

pub(super) struct NativePopup {
    owner: String,
    root: String,
    opener: String,
    pub(super) origin: String,
    pub(super) pending: Option<String>,
}

pub(super) fn is_window_tool(name: &str) -> bool {
    matches!(
        name,
        "browser_windows"
            | "browser_window_status"
            | "browser_wait_window"
            | "browser_switch_window"
            | "browser_close_window"
    )
}

impl Automation {
    pub(super) fn root<'a>(guard: &'a Inner, tab: &'a str) -> &'a str {
        guard.native.get(tab).map_or(tab, |n| n.root.as_str())
    }

    pub(super) fn root_visible(guard: &Inner, tab: &str) -> bool {
        guard
            .by_tab
            .get(Self::root(guard, tab))
            .and_then(|id| guard.views.get(id))
            .is_some_and(|v| v.visible && !v.stuck)
    }

    pub fn register_popup(
        &self,
        owner: &str,
        opener: &str,
        tab: &str,
        origin: &str,
    ) -> Result<(), Fail> {
        if !tab.starts_with("native_") {
            return Err(fail(ACTION_DENIED));
        }
        let bound = self.attach(owner, tab, u64::MAX)?;
        if bound.ignored {
            return Err(fail(VIEW_BUSY));
        }
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        if guard.native.values().filter(|n| n.owner == owner).count() >= 24 {
            Self::destroy_view(&mut guard, &bound.view_id);
            return Err(fail(VIEW_BUSY));
        }
        let root = Self::root(&guard, opener).to_owned();
        let pending = guard
            .by_tab
            .get(opener)
            .and_then(|id| guard.grant_by_view.get(id))
            .and_then(|id| guard.grants.get(id))
            .filter(|g| {
                g.window_label == owner
                    && g.follow_windows
                    && g.level == Level::Trusted
                    && !g.paused
                    && !g.confirming
                    && g.origin == origin
                    && Self::root_visible(&guard, opener)
            })
            .map(|g| g.id.clone());
        guard.native.insert(
            tab.into(),
            NativePopup {
                owner: owner.into(),
                root,
                opener: opener.into(),
                origin: origin.into(),
                pending,
            },
        );
        Ok(())
    }

    // Both the live URL and the grant that existed at creation must still match.
    pub fn popup_loaded(&self, tab: &str, url: &str) {
        if url == "about:blank" {
            return;
        }
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        let Some(entry) = guard.native.get_mut(tab) else {
            return;
        };
        let Ok(live_origin) = policy::page_origin(url) else {
            entry.pending = None;
            return;
        };
        if entry.origin != live_origin {
            entry.origin = live_origin;
            entry.pending = None;
        }
        let Some(gid) = entry.pending.take() else {
            return;
        };
        let opener = entry.opener.clone();
        if !guard
            .grants
            .get(&gid)
            .is_some_and(|g| g.follow_windows && !g.paused && g.level == Level::Trusted)
            || !Self::root_visible(&guard, tab)
            || guard
                .by_tab
                .get(&opener)
                .and_then(|id| guard.grant_by_view.get(id))
                != Some(&gid)
        {
            return;
        }
        if let Some(id) = guard.by_tab.get(tab).cloned() {
            guard.grant_by_view.entry(id).or_insert(gid);
        }
    }

    pub fn popup_destroyed(&self, tab: &str) {
        let mut guard = self.inner.lock();
        if let Some(id) = guard
            .by_tab
            .get(tab)
            .cloned()
            .filter(|_| guard.native.contains_key(tab))
        {
            Self::destroy_view(&mut guard, &id);
        }
    }

    pub(super) fn pause_children(guard: &mut Inner, root: &str) {
        let tabs: Vec<_> = guard
            .native
            .iter_mut()
            .filter(|(_, n)| n.root == root)
            .map(|(tab, n)| {
                n.pending = None;
                tab.clone()
            })
            .collect();
        for tab in tabs {
            if let Some(id) = guard.by_tab.get(&tab).cloned() {
                if let Some(gid) = guard.grant_by_view.get(&id).cloned() {
                    if let Some(g) = guard.grants.get_mut(&gid).filter(|g| g.view_id == id) {
                        g.paused = true;
                        g.confirming = false;
                        g.epoch = g.epoch.wrapping_add(1);
                    }
                }
                Self::cancel_waiters(guard, &id);
            }
        }
    }

    pub(super) fn remove_window(guard: &mut Inner, view_id: &str) {
        let Some(tab) = guard.views.get(view_id).map(|v| v.tab_id.clone()) else {
            return;
        };
        if let Some(n) = guard.native.remove(&tab) {
            if let Some(gid) = guard.grant_by_view.get(view_id).cloned() {
                let parent = [&n.opener, &n.root]
                    .into_iter()
                    .filter_map(|key| guard.by_tab.get(key))
                    .find(|id| guard.grant_by_view.get(*id) == Some(&gid))
                    .cloned();
                if let Some(g) = guard.grants.get_mut(&gid) {
                    if g.view_id != view_id {
                        guard.grant_by_view.remove(view_id);
                    } else if let Some(parent) = parent {
                        g.view_id = parent;
                        g.epoch = g.epoch.wrapping_add(1);
                        g.confirming = false;
                        guard.grant_by_view.remove(view_id);
                    }
                }
            }
        } else {
            let children: Vec<_> = guard
                .native
                .iter()
                .filter(|(_, n)| n.root == tab)
                .filter_map(|(child, _)| guard.by_tab.get(child).cloned())
                .collect();
            for id in children {
                if let Some(session) = guard
                    .grant_by_view
                    .get(&id)
                    .and_then(|gid| guard.grants.get(gid))
                    .map(|g| g.session_id.clone())
                {
                    Self::drop_grant_for_session(guard, &session);
                }
            }
        }
    }

    pub fn popup_owner(&self, tab: &str) -> Option<(String, String)> {
        self.inner
            .lock()
            .native
            .get(tab)
            .map(|n| (n.owner.clone(), n.root.clone()))
    }

    pub fn popup_list(&self, owner: &str, root: &str) -> Vec<Value> {
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        let mut rows = Vec::new();
        for v in guard
            .views
            .values()
            .filter(|v| v.window_label == owner && Self::root(&guard, &v.tab_id) == root)
        {
            let grant = guard
                .grant_by_view
                .get(&v.view_id)
                .and_then(|gid| guard.grants.get(gid));
            rows.push(json!({
                "tabId": v.tab_id, "windowId": v.view_id, "generation": v.generation,
                "origin": guard.native.get(&v.tab_id).map(|n| &n.origin),
                "mode": mode_of(grant, self.clock.now_ms()),
                "active": grant.is_some_and(|g| g.view_id == v.view_id),
            }));
        }
        rows.sort_by_key(|r| (r["tabId"] != root, r["generation"].as_u64()));
        rows
    }

    fn switch_locked(guard: &mut Inner, gid: &str, dest: &str) -> Result<(), Fail> {
        let g = guard.grants.get(gid).ok_or_else(|| fail(NOT_BOUND))?;
        if guard.grant_by_view.get(dest).map(String::as_str) != Some(gid) {
            return Err(fail(ACTION_DENIED));
        }
        let target = guard.views.get(dest).ok_or_else(|| fail(VIEW_GONE))?;
        if g.paused
            || g.confirming
            || !target.visible
            || target.stuck
            || !Self::root_visible(guard, &target.tab_id)
        {
            return Err(fail(PAUSED));
        }
        let previous = g.view_id.clone();
        if previous == dest {
            return Ok(());
        }
        if guard
            .slots
            .get(&previous)
            .is_some_and(|slot| slot.owner.is_some())
        {
            return Err(fail(VIEW_BUSY));
        }
        Self::cancel_waiters(guard, &previous);
        Self::cancel_waiters(guard, dest);
        let g = guard.grants.get_mut(gid).unwrap();
        g.view_id = dest.into();
        g.epoch = g.epoch.wrapping_add(1);
        Ok(())
    }

    pub fn focus_target(&self, owner: &str, tab: &str) -> Result<(), Fail> {
        let mut guard = self.inner.lock();
        self.expire_grants(&mut guard);
        let id = guard
            .by_tab
            .get(tab)
            .cloned()
            .ok_or_else(|| fail(VIEW_GONE))?;
        if !guard
            .views
            .get(&id)
            .is_some_and(|v| v.window_label == owner)
        {
            return Err(fail(ACTION_DENIED));
        }
        if let Some(gid) = guard.grant_by_view.get(&id).cloned() {
            Self::switch_locked(&mut guard, &gid, &id)?;
        }
        Ok(())
    }

    pub(super) fn window_tool(
        &self,
        token: &str,
        session: &str,
        req: &ActionRequest,
        driver: &dyn PageDriver,
    ) -> Result<Value, Fail> {
        let args = req.args.as_object().ok_or_else(|| fail(ACTION_DENIED))?;
        if args.keys().any(|key| match key.as_str() {
            "windowId" => req.tool == "browser_windows",
            "timeoutMs" => {
                req.tool != "browser_wait_window"
                    || !req.args[key].as_u64().is_some_and(|ms| ms <= 10_000)
            }
            _ => true,
        }) {
            return Err(fail(ACTION_DENIED));
        }
        let id = req.args.get("windowId").and_then(Value::as_str);
        if req.args.get("windowId").is_some() && id.is_none() {
            return Err(fail(ACTION_DENIED));
        }
        let timeout = req.args["timeoutMs"].as_u64().unwrap_or(3000).min(10000);
        let deadline = self.clock.now_ms().saturating_add(timeout);
        let mut first_grant = None;
        loop {
            let mut guard = self.inner.lock();
            self.expire_grants(&mut guard);
            if guard.session_token.get(session).map(String::as_str) != Some(token) {
                return Err(fail(NOT_BOUND));
            }
            let gid = guard
                .grant_by_session
                .get(session)
                .cloned()
                .ok_or_else(|| fail(NOT_BOUND))?;
            if first_grant.get_or_insert_with(|| gid.clone()) != &gid {
                return Err(fail(NOT_BOUND));
            }
            let grant = &guard.grants[&gid];
            if grant.paused || grant.confirming {
                return Err(fail(PAUSED));
            }
            let active = grant.view_id.clone();
            let mut rows = Vec::new();
            for (key, _) in guard.grant_by_view.iter().filter(|(_, g)| **g == gid) {
                let Some(view) = guard.views.get(key) else {
                    continue;
                };
                let native = guard.native.get(&view.tab_id);
                let parent = native
                    .and_then(|n| guard.by_tab.get(&n.opener))
                    .filter(|v| guard.grant_by_view.get(*v) == Some(&gid));
                rows.push(json!({"windowId":key,"active":key==&active,
                    "kind":if native.is_some() {"popup"} else {"embedded"},
                    "parentId":parent,"origin":grant.origin,"mode":grant.level.mode()}));
            }
            rows.sort_by_key(|r| r["windowId"].as_str().unwrap_or_default().to_owned());
            match req.tool.as_str() {
                "browser_windows" => return Ok(json!({"activeWindow":active,"windows":rows})),
                "browser_wait_window" => {
                    if let Some(row) = rows
                        .iter()
                        .find(|r| r["kind"] == "popup" && id.map_or(true, |i| r["windowId"] == i))
                    {
                        return Ok(row.clone());
                    }
                    drop(guard);
                    if self.clock.now_ms() >= deadline {
                        return Err(fail(WAIT_TIMEOUT));
                    }
                    std::thread::sleep(Duration::from_millis(75));
                }
                "browser_window_status" => {
                    return rows
                        .into_iter()
                        .find(|r| r["windowId"] == id.unwrap_or(&active))
                        .ok_or_else(|| fail(VIEW_GONE))
                }
                "browser_switch_window" | "browser_close_window" => {
                    let dest = id.ok_or_else(|| fail(ACTION_DENIED))?;
                    if guard.grant_by_view.get(dest) != Some(&gid) {
                        return Err(fail(ACTION_DENIED));
                    }
                    let view = &guard.views[dest];
                    let close = req.tool == "browser_close_window";
                    if close
                        && (grant.level != Level::Trusted
                            || !guard.native.contains_key(&view.tab_id))
                    {
                        return Err(fail(ACTION_DENIED));
                    }
                    if close && guard.slots.get(dest).is_some_and(|s| s.owner.is_some()) {
                        return Err(fail(VIEW_BUSY));
                    }
                    let label = view.native_label.clone();
                    let origin = grant.origin.clone();
                    let epoch = grant.epoch;
                    drop(guard);
                    let live = driver.current_url(&label).map_err(|_| fail(VIEW_GONE))?;
                    if policy::page_origin(&live).ok() != Some(origin) {
                        return Err(fail(ORIGIN_DENIED));
                    }
                    let mut guard = self.inner.lock();
                    self.expire_grants(&mut guard);
                    if !guard
                        .grants
                        .get(&gid)
                        .is_some_and(|g| g.epoch == epoch && !g.paused && !g.confirming)
                        || guard.grant_by_view.get(dest) != Some(&gid)
                    {
                        return Err(fail(PAUSED));
                    }
                    if guard
                        .slots
                        .get(if close { dest } else { &active })
                        .is_some_and(|s| s.owner.is_some())
                    {
                        return Err(fail(VIEW_BUSY));
                    }
                    drop(guard);
                    driver
                        .window_action(&label, close)
                        .map_err(|_| fail(VIEW_GONE))?;
                    if !close {
                        // A failed focus or a simultaneous user takeover must
                        // not leave the new window selected for future writes.
                        let mut guard = self.inner.lock();
                        self.expire_grants(&mut guard);
                        if !guard.grants.get(&gid).is_some_and(|g| g.epoch == epoch) {
                            return Err(fail(PAUSED));
                        }
                        Self::switch_locked(&mut guard, &gid, dest)?;
                    }
                    return Ok(json!({"windowId":dest,"closeRequested":close}));
                }
                _ => return Err(fail(UNSUPPORTED)),
            }
        }
    }
}
