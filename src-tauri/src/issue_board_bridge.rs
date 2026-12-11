//! Host executor: trust check, then the runtime profile's ACP pipe.
//! The ledger never imports this module.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::agent_runtimes::{self, RuntimeProfile};
use crate::issue_board::{self, RunSpec, TaskExecutor};

pub fn start(app: tauri::AppHandle) {
    issue_board::bind_app(app);
    issue_board::start(Arc::new(HostExecutor::default()));
}

#[derive(Clone, Default)]
struct HostExecutor {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    cancel: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pids: Mutex<HashMap<String, u32>>,
}

impl TaskExecutor for HostExecutor {
    fn start(&self, spec: RunSpec) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
        let flag = Arc::new(AtomicBool::new(false));
        self.inner
            .cancel
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .insert(spec.run_id.clone(), Arc::clone(&flag));
        let inner = Arc::clone(&self.inner);
        let run_id = spec.run_id.clone();
        Box::pin(async move {
            let result = drive(spec, flag, Arc::clone(&inner)).await;
            inner
                .cancel
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .remove(&run_id);
            inner
                .pids
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .remove(&run_id);
            result
        })
    }

    fn cancel(&self, run_id: &str) {
        if let Some(flag) = self
            .inner
            .cancel
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .get(run_id)
        {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(pid) = self
            .inner
            .pids
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .get(run_id)
            .copied()
        {
            crate::process_util::kill_process_tree(pid);
        }
    }
}

async fn drive(spec: RunSpec, cancel: Arc<AtomicBool>, inner: Arc<Inner>) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return logged_err(&spec.run_id, issue_board::fail("cancelled", "cancelled"));
    }
    if !cwd_trusted(&spec.cwd) {
        return logged_err(
            &spec.run_id,
            issue_board::fail("cwd_untrusted", "cwd_untrusted"),
        );
    }
    let mut profile = match resolve_profile(&spec.profile_id) {
        Ok(profile) => profile,
        Err(err) => return logged_err(&spec.run_id, err),
    };
    if !spec.model.trim().is_empty() {
        profile.model = spec.model.trim().to_string();
    }
    let claude_file = if profile.kind == "claude" {
        match issue_board::write_claude_config(&spec.agent_id, &spec.cwd) {
            Ok(path) => Some(path),
            Err(err) => {
                return logged_err(&spec.run_id, issue_board::fail("runtime_missing", &err));
            }
        }
    } else {
        None
    };
    let mut extra = Vec::new();
    if let Some(path) = &claude_file {
        extra.push("--mcp-config".into());
        extra.push(path.display().to_string());
    }
    let spawned = agent_runtimes::spawn_acp_pipe_with(&profile, Path::new(&spec.cwd), None, &extra)
        .await
        .map_err(|err| issue_board::fail("runtime_missing", &err));
    let mut pipe = match spawned {
        Ok(pipe) => pipe,
        Err(err) => {
            if let Some(path) = &claude_file {
                let _ = std::fs::remove_file(path);
            }
            return logged_err(&spec.run_id, err);
        }
    };
    if pipe.pid != 0 {
        inner
            .pids
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .insert(spec.run_id.clone(), pipe.pid);
    }
    let mut mcp = issue_board::mcp_server_acp_entry(Some(&spec.agent_id))
        .map(|entry| vec![entry])
        .unwrap_or_default();
    if let Some(entry) = crate::wiki::mcp_server_acp_entry(Some(&spec.cwd)) {
        mcp.push(entry);
    }
    let model = profile.model.trim();
    let label = if model.is_empty() {
        profile.kind.clone()
    } else {
        format!("{} · {model}", profile.kind)
    };
    issue_board::note_run(&spec.run_id, "status", &label);
    let result = speak(&mut pipe, &spec, &profile, &mcp, &cancel).await;
    if let Ok((body, since_ms)) = &result {
        publish_reply(&spec, body, *since_ms);
    } else if let Err(err) = &result {
        note_failure(&spec.run_id, err);
    }
    if pipe.pid != 0 {
        crate::process_util::kill_process_tree(pipe.pid);
    }
    let _ = pipe.child.start_kill();
    let _ = pipe.child.wait().await;
    if let Some(path) = &claude_file {
        let _ = std::fs::remove_file(path);
    }
    issue_board::finish_run_log(&spec.run_id);
    result.map(|_| ())
}

/// Keep the failure text in the run log, then return it unchanged.
fn logged_err(run_id: &str, err: String) -> Result<(), String> {
    note_failure(run_id, &err);
    issue_board::finish_run_log(run_id);
    Err(err)
}

fn note_failure(run_id: &str, err: &str) {
    let (code, detail) = err.split_once('\t').unwrap_or((err, ""));
    let text = if detail.is_empty() || detail == code {
        code.to_string()
    } else {
        format!("{code} · {detail}")
    };
    issue_board::note_run(run_id, "stderr", &text);
}

fn resolve_profile(profile_id: &str) -> Result<RuntimeProfile, String> {
    let id = profile_id.trim();
    if id.is_empty() {
        return Ok(RuntimeProfile {
            id: "atlas-default".into(),
            kind: "atlas".into(),
            label: String::new(),
            binary: String::new(),
            home: String::new(),
            model: String::new(),
            permission: "yolo".into(),
            enabled: true,
        });
    }
    agent_runtimes::load()
        .profiles
        .into_iter()
        .find(|profile| profile.id == id && profile.enabled)
        .ok_or_else(|| issue_board::fail("runtime_missing", "runtime_missing"))
}

fn cwd_trusted(cwd: &str) -> bool {
    let cwd = cwd.trim();
    let path = Path::new(cwd);
    if cwd.is_empty() || !path.is_absolute() || !path.is_dir() {
        return false;
    }
    let want = norm(cwd);
    crate::store::load_projects().into_iter().any(|project| {
        project.trusted
            && project
                .ssh_alias
                .as_deref()
                .map(str::trim)
                .filter(|alias| !alias.is_empty())
                .is_none()
            && norm(&project.path) == want
    })
}

fn norm(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    #[cfg(windows)]
    {
        trimmed.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed.to_string()
    }
}

async fn speak(
    pipe: &mut agent_runtimes::AcpPipe,
    spec: &RunSpec,
    profile: &RuntimeProfile,
    mcp: &[Value],
    cancel: &AtomicBool,
) -> Result<(String, i64), String> {
    let stdin = std::mem::replace(&mut pipe.stdin, Box::new(tokio::io::sink()));
    let stdout = std::mem::replace(&mut pipe.stdout, Box::new(tokio::io::empty()));
    let stderr = pipe.stderr.take();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        let mut stdin = stdin;
        while let Some(line) = out_rx.recv().await {
            if stdin.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if stdin.write_all(b"\n").await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
    });
    let (line_tx, mut line_rx) = mpsc::unbounded_channel::<Option<String>>();
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout);
        let mut buf = String::new();
        loop {
            buf.clear();
            match lines.read_line(&mut buf).await {
                Ok(0) | Err(_) => {
                    let _ = line_tx.send(None);
                    break;
                }
                Ok(_) => {
                    let line = buf.trim().to_string();
                    if !line.is_empty() && line_tx.send(Some(line)).is_err() {
                        break;
                    }
                }
            }
        }
    });
    if let Some(stderr) = stderr {
        let run_id = spec.run_id.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr);
            let mut buf = String::new();
            loop {
                buf.clear();
                if lines.read_line(&mut buf).await.unwrap_or(0) == 0 {
                    break;
                }
                let line = buf.trim();
                if !line.is_empty() {
                    issue_board::note_run(&run_id, "stderr", line);
                }
            }
        });
    }

    let init_id = 1u64;
    if out_tx
        .send(rpc(
            init_id,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientInfo": { "name": "atlas-issues", "version": "0.1.0" },
                "capabilities": {}
            }),
        ))
        .is_err()
    {
        return Err(issue_board::fail("prompt_failed", "disconnected"));
    }
    let init = wait_result(
        &out_tx,
        &mut line_rx,
        init_id,
        Some(45),
        cancel,
        None,
        &spec.run_id,
    )
    .await?;
    let mut next_id = 2u64;
    if crate::acp_client::init_offers_auth_method(&init, "cursor_login") {
        let auth_id = next_id;
        next_id += 1;
        if out_tx
            .send(rpc(
                auth_id,
                "authenticate",
                json!({ "methodId": "cursor_login" }),
            ))
            .is_err()
        {
            return Err(issue_board::fail("prompt_failed", "disconnected"));
        }
        wait_result(
            &out_tx,
            &mut line_rx,
            auth_id,
            Some(120),
            cancel,
            None,
            &spec.run_id,
        )
        .await?;
    }
    let mut models = crate::agent_runtimes::cursor_model::advertised_models_from_result(&init);

    let new_id = next_id;
    next_id += 1;
    if out_tx
        .send(rpc(
            new_id,
            "session/new",
            json!({ "cwd": spec.cwd, "mcpServers": mcp }),
        ))
        .is_err()
    {
        return Err(issue_board::fail("prompt_failed", "disconnected"));
    }
    let created = wait_result(
        &out_tx,
        &mut line_rx,
        new_id,
        Some(45),
        cancel,
        None,
        &spec.run_id,
    )
    .await?;
    let session_models =
        crate::agent_runtimes::cursor_model::advertised_models_from_result(&created);
    if !session_models.is_empty() {
        models = session_models;
    }
    let session_id = created
        .get("sessionId")
        .or_else(|| created.pointer("/session/sessionId"))
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if session_id.is_empty() {
        return Err(issue_board::fail("prompt_failed", "missing session id"));
    }
    if !profile.model.trim().is_empty() {
        let resolved = if profile.kind == "cursor" {
            crate::agent_runtimes::cursor_model::resolve_cursor_model(profile.model.trim(), &models)
        } else {
            Some(profile.model.trim().to_string())
        };
        if let Some(model_id) = resolved {
            let set_id = next_id;
            next_id += 1;
            if out_tx
                .send(rpc(
                    set_id,
                    "session/set_model",
                    json!({ "sessionId": session_id, "modelId": model_id }),
                ))
                .is_err()
            {
                return Err(issue_board::fail("model_rejected", "disconnected"));
            }
            if let Err(err) = wait_result(
                &out_tx,
                &mut line_rx,
                set_id,
                Some(30),
                cancel,
                None,
                &spec.run_id,
            )
            .await
            {
                if err.starts_with("cancelled\t") {
                    return Err(err);
                }
                // Cursor rejects plain names such as `grok-4.7`. A refused id
                // must not skip the review; the CLI keeps its default model.
                if profile.kind != "cursor" || cursor_model_error_stops_run(&err) {
                    return Err(issue_board::fail("model_rejected", err.trim()));
                }
            }
        }
    }
    let prompt_id = next_id;
    let since_ms = issue_board::now_ms();
    if out_tx
        .send(rpc(
            prompt_id,
            "session/prompt",
            json!({
                "sessionId": session_id,
                "prompt": [{ "type": "text", "text": spec.prompt }]
            }),
        ))
        .is_err()
    {
        return Err(issue_board::fail("prompt_failed", "disconnected"));
    }
    let mut reply = String::new();
    let result = wait_result(
        &out_tx,
        &mut line_rx,
        prompt_id,
        None,
        cancel,
        Some(&mut reply),
        &spec.run_id,
    )
    .await?;
    if reply.trim().is_empty() {
        reply = result_text(&result);
    }
    Ok((reply, since_ms))
}

fn rpc(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

async fn wait_result(
    out: &mpsc::UnboundedSender<String>,
    lines: &mut mpsc::UnboundedReceiver<Option<String>>,
    want: u64,
    timeout_secs: Option<u64>,
    cancel: &AtomicBool,
    mut reply: Option<&mut String>,
    run_id: &str,
) -> Result<Value, String> {
    let deadline = timeout_secs.map(|secs| Instant::now() + Duration::from_secs(secs));
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(issue_board::fail("cancelled", "cancelled"));
        }
        let slice = match deadline {
            Some(deadline) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(issue_board::fail("prompt_failed", "timed out"));
                }
                left.min(Duration::from_millis(200))
            }
            None => Duration::from_millis(200),
        };
        tokio::select! {
            _ = tokio::time::sleep(slice) => {}
            line = lines.recv() => {
                match line {
                    Some(Some(line)) => {
                        issue_board::observe_stdout(run_id, &line);
                        if let Some(buf) = reply.as_mut() {
                            if let Some(chunk) = message_chunk(&line) {
                                push_reply(buf, &chunk);
                            }
                        }
                        if let Some(done) = handle_line(out, &line, want, run_id)? {
                            return Ok(done);
                        }
                    }
                    _ => {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(issue_board::fail("cancelled", "cancelled"));
                        }
                        return Err(issue_board::fail("prompt_failed", "disconnected"));
                    }
                }
            }
        }
    }
}

fn handle_line(
    out: &mpsc::UnboundedSender<String>,
    line: &str,
    want: u64,
    run_id: &str,
) -> Result<Option<Value>, String> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Ok(None);
    };
    if value.get("method").and_then(|method| method.as_str()) == Some("session/request_permission")
    {
        let id = value.get("id").and_then(|id| id.as_u64()).unwrap_or(0);
        let title = value
            .pointer("/params/toolCall/title")
            .or_else(|| value.pointer("/params/title"))
            .and_then(|item| item.as_str())
            .unwrap_or("");
        issue_board::observe_permission(run_id, title);
        let option = value
            .pointer("/params/options/0/optionId")
            .and_then(|item| item.as_str())
            .filter(|item| !item.is_empty())
            .unwrap_or("allow");
        let _ = out.send(
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "outcome": { "outcome": "selected", "optionId": option } }
            })
            .to_string(),
        );
        return Ok(None);
    }
    let Some(id) = value.get("id").and_then(|id| id.as_u64()) else {
        return Ok(None);
    };
    if id != want {
        return Ok(None);
    }
    if value.get("error").is_some() {
        let message = value
            .pointer("/error/message")
            .and_then(|item| item.as_str())
            .unwrap_or("request failed");
        return Err(issue_board::fail("prompt_failed", message));
    }
    if let Some(result) = value.get("result").cloned() {
        return Ok(Some(result));
    }
    Ok(None)
}

fn publish_reply(spec: &RunSpec, body: &str, since_ms: i64) {
    let body = body.trim();
    if body.is_empty() {
        return;
    }
    let issue_id = spec.issue_id.clone();
    let agent_id = spec.agent_id.clone();
    let body = body.to_string();
    let _ = issue_board::with_conn(|conn| {
        let actor = issue_board::list_agents(conn)?
            .into_iter()
            .find(|agent| agent.id == agent_id)
            .map(|agent| agent.name)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "agent".into());
        issue_board::record_run_reply(conn, &issue_id, &actor, &body, since_ms)?;
        Ok(())
    });
}

/// A dropped pipe stops the run. A rejected model id does not.
fn cursor_model_error_stops_run(err: &str) -> bool {
    let message = err
        .split_once('\t')
        .map(|(_, message)| message)
        .unwrap_or(err);
    message.contains("disconnected")
}

fn message_chunk(line: &str) -> Option<String> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("method").and_then(|method| method.as_str()) != Some("session/update") {
        return None;
    }
    let update = value.pointer("/params/update")?;
    let kind = update
        .get("sessionUpdate")
        .or_else(|| update.get("session_update"))
        .and_then(|item| item.as_str())
        .unwrap_or("");
    if kind != "agent_message_chunk" {
        return None;
    }
    let text = chunk_text(update);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn result_text(result: &Value) -> String {
    let mut out = String::new();
    if let Some(text) = result.get("text").and_then(|value| value.as_str()) {
        out.push_str(text);
    }
    if let Some(items) = result.get("content").and_then(|value| value.as_array()) {
        for item in items {
            if let Some(text) = item.get("text").and_then(|value| value.as_str()) {
                out.push_str(text);
            }
        }
    }
    out
}

fn chunk_text(update: &Value) -> String {
    if let Some(text) = update.get("text").and_then(|value| value.as_str()) {
        return text.to_string();
    }
    if let Some(text) = update.get("content").and_then(|value| value.as_str()) {
        return text.to_string();
    }
    if let Some(text) = update
        .pointer("/content/text")
        .and_then(|value| value.as_str())
    {
        return text.to_string();
    }
    if let Some(items) = update.get("content").and_then(|value| value.as_array()) {
        let mut out = String::new();
        for item in items {
            if let Some(text) = item.get("text").and_then(|value| value.as_str()) {
                out.push_str(text);
            } else if let Some(text) = item.as_str() {
                out.push_str(text);
            }
        }
        return out;
    }
    String::new()
}

fn push_reply(buf: &mut String, chunk: &str) {
    const MAX: usize = 8_000;
    if buf.chars().count() >= MAX {
        return;
    }
    buf.push_str(chunk);
    if buf.chars().count() > MAX {
        *buf = buf.chars().take(MAX).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::{cursor_model_error_stops_run, message_chunk, push_reply};

    #[test]
    fn cursor_invalid_model_still_prompts() {
        assert!(!cursor_model_error_stops_run(
            "prompt_failed\tInvalid params"
        ));
        assert!(cursor_model_error_stops_run("prompt_failed\tdisconnected"));
    }

    #[test]
    fn assistant_chunks_become_the_reply() {
        let line = r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"审核通过"}}}}"#;
        assert_eq!(message_chunk(line).as_deref(), Some("审核通过"));
        assert!(message_chunk(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"思考"}}}}"#
        )
        .is_none());
        let mut buf = String::new();
        push_reply(&mut buf, "审核");
        push_reply(&mut buf, "通过");
        assert_eq!(buf, "审核通过");
    }
}
