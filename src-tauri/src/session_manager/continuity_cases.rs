fn streaming() -> SessionManager {
    let mgr = SessionManager::new();
    let mut s = ready_session("chat", "proc", "old", "official");
    s.prompt_in_flight = true;
    *mgr.inner.lock() = Some(s);
    mgr
}

fn still_routed(mgr: &SessionManager) {
    let g = mgr.inner.lock();
    let s = g.as_ref().unwrap();
    let hint = SessionRouteHint {
        app_session_id: s.app_session_id.clone(),
        process_id: s.process_id.clone(),
        agent_session_id: s.meta.agent_session_id.clone(),
        prompt_in_flight: s.prompt_in_flight,
        exclusive_process: false,
    };
    assert_eq!(
        resolve_turn_event_route("proc", Some("old"), Some(&hint), &[], &[]),
        TurnEventRoute::Live
    );
}

#[tokio::test]
async fn r01_effort_keeps_stream_binding() {
    let mgr = streaming();
    mgr.change_effort(None, "medium".into(), Some("chat"), true)
        .await
        .unwrap();
    still_routed(&mgr);
    assert!(mgr.pending_soft_respawn.lock()["chat"].invalidate_agent_id);
}

#[tokio::test]
async fn r02_open_tool_delays_effort_even_after_prompt_complete() {
    let mgr = streaming();
    mgr.with_session_mut("chat", |s| {
        s.prompt_in_flight = false;
        s.open_tool_ids.insert("call".into());
    });
    mgr.change_effort(None, "high".into(), Some("chat"), true)
        .await
        .unwrap();
    still_routed(&mgr);
    assert_eq!(mgr.inner.lock().as_ref().unwrap().open_tool_ids.len(), 1);
}

#[tokio::test]
async fn r03_latest_effort_wins_and_one_respawn_is_queued() {
    let mgr = streaming();
    for choice in ["medium", "high", "low"] {
        mgr.change_effort(None, choice.into(), Some("chat"), true)
            .await
            .unwrap();
    }
    mgr.queue_respawn("chat", "settings", false);
    assert_eq!(
        mgr.inner.lock().as_ref().unwrap().meta.effort.as_deref(),
        Some("low")
    );
    assert_eq!(mgr.pending_soft_respawn.lock().len(), 1);
    assert!(mgr.pending_soft_respawn.lock()["chat"].invalidate_agent_id);
    still_routed(&mgr);
}

#[tokio::test]
async fn r04_provider_waits_for_history_reconciliation() {
    let mgr = streaming();
    mgr.protect_turn("chat", "turn");
    mgr.with_session_mut("chat", |s| s.prompt_in_flight = false);
    mgr.invalidate_spawn_flags_inner(None, "chat", "session_provider")
        .await;
    still_routed(&mgr);
    assert!(mgr.pending_soft_respawn.lock()["chat"].invalidate_agent_id);
}

#[tokio::test]
async fn r05_mcp_preserves_resume_id() {
    let mgr = streaming();
    mgr.queue_respawn("chat", "settings", false);
    mgr.apply_pending_respawn(None, "chat").await;
    assert!(!mgr.pending_soft_respawn.lock()["chat"].invalidate_agent_id);
    mgr.with_session_mut("chat", |s| s.prompt_in_flight = false);
    mgr.apply_pending_respawn(None, "chat").await;
    assert!(mgr.pending_soft_respawn.lock().is_empty());
    still_routed(&mgr);
}

#[tokio::test]
async fn r06_switch_focus_while_pending() {
    let mgr = streaming();
    mgr.invalidate_spawn_flags_inner(None, "chat", "effort")
        .await;
    let old = mgr.inner.lock().take().unwrap();
    mgr.background.lock().insert("chat".into(), old);
    *mgr.inner.lock() = Some(ready_session(
        "other",
        "other-proc",
        "other-agent",
        "official",
    ));
    mgr.apply_pending_respawn(None, "chat").await;
    assert!(mgr.background.lock()["chat"].prompt_in_flight);
    assert_eq!(
        mgr.background.lock()["chat"]
            .meta
            .agent_session_id
            .as_deref(),
        Some("old")
    );
    assert_eq!(
        mgr.inner
            .lock()
            .as_ref()
            .unwrap()
            .meta
            .agent_session_id
            .as_deref(),
        Some("other-agent")
    );
}

#[tokio::test]
async fn r07_shared_process_routes_to_old_owner_only() {
    let mgr = streaming();
    mgr.invalidate_spawn_flags_inner(None, "chat", "effort")
        .await;
    let a = SessionRouteHint {
        app_session_id: "chat".into(),
        process_id: "proc".into(),
        agent_session_id: mgr
            .inner
            .lock()
            .as_ref()
            .unwrap()
            .meta
            .agent_session_id
            .clone(),
        prompt_in_flight: true,
        exclusive_process: false,
    };
    let b = SessionRouteHint {
        app_session_id: "other".into(),
        agent_session_id: Some("other-agent".into()),
        ..a.clone()
    };
    for (agent, expected) in [
        ("old", TurnEventRoute::Live),
        ("other-agent", TurnEventRoute::Background("other".into())),
        ("unknown", TurnEventRoute::Drop),
    ] {
        assert_eq!(
            resolve_turn_event_route("proc", Some(agent), Some(&a), std::slice::from_ref(&b), &[]),
            expected
        );
    }
}

#[test]
fn r08_cancel_then_flush_once_after_cleanup() {
    let _lock = crate::paths::APP_HOME_ENV_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let previous = std::env::var_os("GROK_APP_HOME");
    let tmp = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::env::set_var("GROK_APP_HOME", &tmp);
    crate::paths::ensure_app_dirs().unwrap();
    let result = std::panic::catch_unwind(|| {
        let mgr = streaming();
        store::save_sessions_index(&[mgr.inner.lock().as_ref().unwrap().meta.clone()]).unwrap();
        mgr.protect_turn("chat", "cancelled");
        mgr.queue_respawn("chat", "effort", true);
        mgr.with_session_mut("chat", |s| s.prompt_in_flight = false);
        tauri::async_runtime::block_on(mgr.apply_pending_respawn(None, "chat"));
        assert_eq!(
            store::load_sessions_index()[0].agent_session_id.as_deref(),
            Some("old")
        );
        mgr.release_turn("chat", "cancelled");
        tauri::async_runtime::block_on(mgr.apply_pending_respawn(None, "chat"));
        assert!(store::load_sessions_index()[0].agent_session_id.is_none());
        let guard = mgr.inner.lock();
        assert!(guard.as_ref().unwrap().meta.agent_session_id.is_none());
        assert!(guard.as_ref().unwrap().needs_history_bootstrap);
        assert!(mgr.pending_soft_respawn.lock().is_empty());
    });
    match previous {
        Some(p) => std::env::set_var("GROK_APP_HOME", p),
        None => std::env::remove_var("GROK_APP_HOME"),
    }
    let _ = std::fs::remove_dir_all(tmp);
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

#[tokio::test]
async fn r12_old_completion_cannot_release_the_next_turn() {
    let mgr = streaming();
    mgr.protect_turn("chat", "old");
    mgr.queue_respawn("chat", "effort", true);
    mgr.protect_turn("chat", "new");
    mgr.release_turn("chat", "old");
    mgr.with_session_mut("chat", |s| s.prompt_in_flight = false);
    mgr.apply_pending_respawn(None, "chat").await;
    still_routed(&mgr);
    assert_eq!(mgr.reconciling_turns.lock()["chat"].0, "new");
    assert!(mgr.pending_soft_respawn.lock().contains_key("chat"));
}
