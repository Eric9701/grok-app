//! Support zip: Doctor snapshot + redacted logs for bug reports.
//! Never includes secrets.json, OS keychain material, auth tokens, or raw API keys.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use chrono::Utc;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;
use zip::ZipWriter;

use crate::paths;
use crate::store;

/// Wall-clock budget for CLI probe during diagnostic export (must not block).
const EXPORT_CLI_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Best-effort CLI probe with a hard wall-clock timeout so export never stalls
/// when `grok --version` hangs on a bad path.
fn soft_cli_probe_for_export(manual_path: Option<&str>) -> serde_json::Value {
    let manual = manual_path.map(|s| s.to_string());
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("export-cli-probe".into())
        .spawn(move || {
            let probe = crate::cli_probe::probe_cli(manual.as_deref());
            let _ = tx.send(serde_json::json!({
                "found": probe.found,
                "path": probe.path,
                "version": probe.version,
                "source": probe.source,
            }));
        });
    match rx.recv_timeout(EXPORT_CLI_PROBE_TIMEOUT) {
        Ok(v) => v,
        Err(_) => serde_json::json!({
            "found": null,
            "skipped": true,
            "reason": "cli_probe_timeout",
            "timeoutSecs": EXPORT_CLI_PROBE_TIMEOUT.as_secs(),
        }),
    }
}

const MAX_LOG_FILES: usize = 12;
const MAX_LOG_BYTES_EACH: u64 = 512 * 1024;

/// Max bytes accepted for an optional stall-timeline snapshot from the UI.
const MAX_STALL_TIMELINE_BYTES: usize = 256 * 1024;

/// Build a support zip under the system temp dir (caller may move/reveal it).
///
/// `stall_timeline_json` is an optional Reliability-center stall timeline snapshot
/// (structured signals only). Always redacted; never required.
pub fn write_support_bundle(
    doctor_json: &str,
    stall_timeline_json: Option<&str>,
) -> Result<PathBuf, String> {
    let root = paths::app_data_root();
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let out = std::env::temp_dir().join(format!("grok-app-support-{stamp}.zip"));

    let file = fs::File::create(&out).map_err(|e| format!("create zip: {e}"))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // 1) Doctor report (already structured; scrub any leaked secrets)
    let doctor_safe = store::redact_text(doctor_json);
    zip.start_file("doctor.json", opts)
        .map_err(|e| format!("zip doctor: {e}"))?;
    zip.write_all(doctor_safe.as_bytes())
        .map_err(|e| format!("write doctor: {e}"))?;

    // 2) Safe settings snapshot (no secrets)
    if let Ok(settings_raw) = fs::read_to_string(paths::settings_file()) {
        let scrubbed = store::redact_settings_json(&settings_raw);
        zip.start_file("settings.json", opts)
            .map_err(|e| format!("zip settings: {e}"))?;
        zip.write_all(scrubbed.as_bytes())
            .map_err(|e| format!("write settings: {e}"))?;
    }

    // 3) Environment / versions (no home path expansion of secrets)
    // Soft CLI probe: app + CLI version for community bug reports; never blocks.
    let settings = store::load_settings();
    let cli = soft_cli_probe_for_export(settings.manual_cli_path.as_deref());
    let meta = serde_json::json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "generatedAt": Utc::now().to_rfc3339(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "dataRootExists": root.is_dir(),
        "sessionCount": store::load_sessions_index().len(),
        "projectCount": store::load_projects().len(),
        "hasStallTimeline": stall_timeline_json
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false),
        "cli": cli,
    });
    let meta_s = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    zip.start_file("meta.json", opts)
        .map_err(|e| format!("zip meta: {e}"))?;
    zip.write_all(meta_s.as_bytes())
        .map_err(|e| format!("write meta: {e}"))?;

    // 3b) Optional Reliability-center stall timeline (redacted structured snapshot)
    if let Some(raw) = stall_timeline_json.map(str::trim).filter(|s| !s.is_empty()) {
        let capped = if raw.len() > MAX_STALL_TIMELINE_BYTES {
            // Prefer keeping a truncated valid-ish prefix over dropping entirely.
            &raw[..MAX_STALL_TIMELINE_BYTES]
        } else {
            raw
        };
        let scrubbed = store::redact_text(capped);
        zip.start_file("stall-timeline.json", opts)
            .map_err(|e| format!("zip stall-timeline: {e}"))?;
        zip.write_all(scrubbed.as_bytes())
            .map_err(|e| format!("write stall-timeline: {e}"))?;
    }

    // 4) Recent log files (capped + redacted)
    let log_dir = root.join("logs");
    if log_dir.is_dir() {
        let mut entries: Vec<(SystemTime, PathBuf)> = fs::read_dir(&log_dir)
            .map_err(|e| format!("read logs: {e}"))?
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if !p.is_file() {
                    return None;
                }
                let modified = e.metadata().ok()?.modified().ok()?;
                Some((modified, p))
            })
            .collect();
        entries.sort_by_key(|b| std::cmp::Reverse(b.0));
        for (i, (_mtime, path)) in entries.into_iter().take(MAX_LOG_FILES).enumerate() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("log-{i}.txt"));
            // Skip anything that looks like secrets dump
            let lower = name.to_ascii_lowercase();
            if lower.contains("secret") || lower.contains("auth") || lower.contains("token") {
                continue;
            }
            let text = read_capped_text(&path, MAX_LOG_BYTES_EACH)?;
            let scrubbed = store::redact_text(&text);
            zip.start_file(format!("logs/{name}"), opts)
                .map_err(|e| format!("zip log {name}: {e}"))?;
            zip.write_all(scrubbed.as_bytes())
                .map_err(|e| format!("write log {name}: {e}"))?;
        }
    }

    // README for the recipient
    let readme = "Atlas support bundle\n\
\n\
Contents:\n\
- doctor.json — health checks (paths only, no keys)\n\
- settings.json — app settings with secrets redacted\n\
- meta.json — app/OS/CLI versions and counts (CLI probe may be skipped on timeout)\n\
- stall-timeline.json — optional Reliability-center stall snapshot (redacted)\n\
- logs/ — recent log files (redacted, size-capped)\n\
\n\
This archive never includes secrets.json or account auth snapshots.\n\
Full chat journals use session → Export diagnostic package (separate zip).\n\
";
    zip.start_file("README.txt", opts)
        .map_err(|e| format!("zip readme: {e}"))?;
    zip.write_all(readme.as_bytes())
        .map_err(|e| format!("write readme: {e}"))?;

    zip.finish().map_err(|e| format!("finish zip: {e}"))?;
    Ok(out)
}

fn read_capped_text(path: &Path, max_bytes: u64) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let len = meta.len();
    if len > max_bytes {
        // Tail the file so recent errors are kept. Read bytes, then snap to
        // the next newline so the first kept row is a whole line / JSON object.
        // Lossy decode: a cut inside a UTF-8 character must not drop the file.
        let skip = len - max_bytes;
        file.seek(SeekFrom::Start(skip))
            .map_err(|e| format!("seek {}: {e}", path.display()))?;
        let mut raw = Vec::with_capacity(max_bytes as usize);
        file.read_to_end(&mut raw)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        let (body, aligned_extra) = align_tail_to_line(&raw);
        let text = String::from_utf8_lossy(body);
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("log");
        Ok(format!(
            "[…truncated {skip} bytes from start of {name}; aligned past {aligned_extra} more bytes to the next line…]\n{text}"
        ))
    } else {
        let mut raw = Vec::new();
        file.read_to_end(&mut raw)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        Ok(String::from_utf8_lossy(&raw).into_owned())
    }
}

/// Drop a partial first line. Returns the kept tail and how many leading bytes
/// were discarded to reach the next line. No newline → keep the raw tail.
fn align_tail_to_line(raw: &[u8]) -> (&[u8], usize) {
    match raw.iter().position(|b| *b == b'\n') {
        Some(i) if i + 1 < raw.len() => (&raw[i + 1..], i + 1),
        _ => (raw, 0),
    }
}

const EVENTS_SUMMARY_GAP_SECS: i64 = 60;
const EVENTS_SUMMARY_MAX_GAPS: usize = 32;

/// Lightweight full-file index for a truncated `events.jsonl`.
/// Counts turns, stop reasons, and errors, and lists tool spans longer than 60s.
fn summarize_events_jsonl(path: &Path) -> String {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) => {
            return serde_json::json!({ "error": err.to_string() }).to_string();
        }
    };
    let mut turn_started = 0u64;
    let mut turn_completed = 0u64;
    let mut tool_failures = 0u64;
    let mut errors = 0u64;
    let mut lines = 0u64;
    let mut stop_reasons: BTreeMap<String, u64> = BTreeMap::new();
    let mut open: HashMap<String, (String, i64)> = HashMap::new();
    let mut gaps: Vec<serde_json::Value> = Vec::new();
    let mut invalid = 0u64;
    let mut truncated = false;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let read = Read::by_ref(&mut reader)
            .take(MAX_AGENT_FILE_BYTES + 1)
            .read_until(b'\n', &mut buf);
        match read {
            Ok(0) => break,
            Err(_) => {
                invalid += 1;
                break;
            }
            Ok(n) if n as u64 > MAX_AGENT_FILE_BYTES => {
                invalid += 1;
                if buf.last() != Some(&b'\n') && reader.skip_until(b'\n').is_err() {
                    break;
                }
                continue;
            }
            Ok(_) => {}
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            invalid += 1;
            continue;
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            invalid += 1;
            continue;
        };
        lines += 1;
        let kind = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "turn_started" => turn_started += 1,
            "turn_completed" | "turn_ended" => {
                turn_completed += 1;
                if let Some(reason) = value
                    .get("stop_reason")
                    .or_else(|| value.get("stopReason"))
                    .or_else(|| value.get("outcome"))
                    .and_then(|v| v.as_str())
                {
                    if reason.len() <= 128
                        && (stop_reasons.len() < 128 || stop_reasons.contains_key(reason))
                    {
                        *stop_reasons.entry(reason.to_string()).or_default() += 1;
                    } else {
                        truncated = true;
                    }
                }
            }
            "error" => errors += 1,
            "tool_started" | "tool_call" => {
                if let (Some(id), Some(ts)) = (event_tool_id(&value), event_unix_secs(&value)) {
                    let name = value
                        .get("tool_name")
                        .or_else(|| value.get("toolName"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if id.len() <= 256 && name.len() <= 256 && open.len() < 4096 {
                        open.insert(id, (name, ts));
                    } else {
                        truncated = true;
                    }
                }
            }
            "tool_completed" | "tool_call_update" => {
                if kind == "tool_completed"
                    && matches!(value["outcome"].as_str(), Some("error" | "failed"))
                {
                    tool_failures += 1;
                }
                let Some(id) = event_tool_id(&value) else {
                    continue;
                };
                let Some((name, start)) = open.remove(&id) else {
                    continue;
                };
                let Some(end) = event_unix_secs(&value) else {
                    continue;
                };
                let secs = end.saturating_sub(start);
                if secs >= EVENTS_SUMMARY_GAP_SECS && gaps.len() < EVENTS_SUMMARY_MAX_GAPS {
                    gaps.push(serde_json::json!({
                        "toolCallId": id,
                        "tool": name,
                        "startUnix": start,
                        "endUnix": end,
                        "secs": secs,
                    }));
                }
            }
            _ => {
                if kind.contains("error") {
                    errors += 1;
                }
            }
        }
    }
    let summary = serde_json::json!({
        "source": path.file_name().and_then(|s| s.to_str()).unwrap_or("events.jsonl"),
        "lines": lines,
        "invalidLines": invalid,
        "truncated":truncated,
        "turnStarted": turn_started,
        "turnCompleted": turn_completed,
        "toolFailures": tool_failures,
        "errors": errors,
        "stopReasons": stop_reasons,
        "longToolGaps": gaps,
        "gapThresholdSecs": EVENTS_SUMMARY_GAP_SECS,
    });
    let text = serde_json::to_string_pretty(&summary).unwrap_or_else(|_| "{}".into());
    if text.len() > 64 * 1024 {
        serde_json::json!({"lines":lines,"invalidLines":invalid,"turnStarted":turn_started,
            "turnCompleted":turn_completed,"errors":errors,"truncated":true})
        .to_string()
    } else {
        text
    }
}

fn event_tool_id(value: &serde_json::Value) -> Option<String> {
    value
        .get("tool_call_id")
        .or_else(|| value.get("toolCallId"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn event_unix_secs(value: &serde_json::Value) -> Option<i64> {
    let raw = value
        .get("ts")
        .or_else(|| value.get("timestamp"))
        .or_else(|| value.get("time"))?;
    if let Some(n) = raw.as_i64() {
        return Some(if n > 10_000_000_000 { n / 1000 } else { n });
    }
    let text = raw.as_str()?;
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|dt| dt.timestamp())
}

const MAX_AGENT_FILES: usize = 24;
const MAX_AGENT_FILE_BYTES: u64 = 768 * 1024;
const MAX_AGENT_TOTAL_BYTES: u64 = 6 * 1024 * 1024;

/// Only aggregate top-level totals once per observed agent. Parent totals
/// already include child requests. Never export historical prompts or paths.
fn session_inference_summary(
    history: &serde_json::Value,
    mut lookup: impl FnMut(&str) -> Option<PathBuf>,
) -> serde_json::Value {
    use serde_json::json;
    const KEYS: [&str; 8] = [
        "attempts",
        "logicalCalls",
        "inputTotal",
        "outputTotal",
        "cacheRead",
        "missingInput",
        "missingOutput",
        "failed",
    ];
    let mut totals = [0u64; KEYS.len()];
    let mut seen = std::collections::HashSet::new();
    let mut generations = Vec::new();
    let mut counted = 0;
    let mut incomplete = history["history"]["truncated"] != false;
    for row in history["history"]["bindings"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
    {
        let Some(id) = row["agentSessionId"].as_str() else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let summary = (|| {
            if id.is_empty()
                || id.len() > 128
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return None;
            }
            let dir = lookup(id)?;
            if !fs::symlink_metadata(&dir).ok()?.is_dir() {
                return None;
            }
            let path = dir.join("inference_summary.json");
            let meta = fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > MAX_AGENT_FILE_BYTES {
                return None;
            }
            let v: serde_json::Value = serde_json::from_reader(BufReader::new(
                fs::File::open(path).ok()?.take(MAX_AGENT_FILE_BYTES),
            ))
            .ok()?;
            if v["schemaVersion"] != 1 {
                return None;
            }
            let mut values = [0u64; KEYS.len()];
            for (i, k) in KEYS.iter().enumerate() {
                values[i] = v["totals"][*k].as_u64()?;
            }
            Some((
                values,
                v["incomplete"] != false || v["droppedEvents"].as_u64() != Some(0),
            ))
        })();
        if let Some((values, partial)) = summary {
            let mut row_totals = json!({});
            for (i, k) in KEYS.iter().enumerate() {
                totals[i] = totals[i].saturating_add(values[i]);
                row_totals[*k] = json!(values[i]);
            }
            counted += 1;
            incomplete |= partial;
            generations.push(json!({"agentSessionId":id,"totals":row_totals,"incomplete":partial}));
        } else {
            incomplete = true;
            generations.push(json!({"agentSessionId":id,"status":"unavailable"}));
        }
    }
    let mut combined = json!(null);
    if counted > 0 {
        for (i, k) in KEYS.iter().enumerate() {
            combined[*k] = json!(totals[i]);
        }
    }
    json!({"schemaVersion":1,"scope":"observed_agent_generations","coverage":"partial",
        "incomplete":incomplete || counted == 0,"countedAgents":counted,
        "totals":combined,"generations":generations})
}

/// Full session diagnostic zip for bug reports (messages, meta, logs, agent trail).
/// Never includes secrets.json, auth tokens, or raw API keys.
///
/// `runtime_json` is optional live/parked process snapshot from SessionManager.
pub fn write_session_bundle(
    session_id: &str,
    runtime_json: Option<serde_json::Value>,
) -> Result<PathBuf, String> {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return Err("session id is empty".into());
    }

    let meta = store::load_sessions_index()
        .into_iter()
        .find(|s| s.id == session_id)
        .ok_or_else(|| format!("session not found: {session_id}"))?;

    let messages = store::load_messages(session_id);
    let settings = store::load_settings();
    let projects = store::load_projects();
    let project = meta
        .project_id
        .as_ref()
        .and_then(|pid| projects.iter().find(|p| &p.id == pid).cloned());
    let project_path = project.as_ref().map(|p| p.path.clone());

    let history = store::agent_usage_index::export(session_id, meta.agent_session_id.as_deref());
    let fallback = previous_agent(&history).filter(|_| meta.agent_session_id.is_none());
    let selected = meta.agent_session_id.as_deref().or(fallback);
    let agent_dir = selected.and_then(|aid| {
        paths::find_agent_session_dir(aid, project_path.as_deref(), &settings.session_data_mode)
    });

    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let short_id: String = session_id.chars().take(8).collect();
    let out = std::env::temp_dir().join(format!("grok-app-session-{short_id}-{stamp}.zip"));

    let file = fs::File::create(&out).map_err(|e| format!("create zip: {e}"))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // ── meta.json ──────────────────────────────────────────────────────────
    let export_meta = serde_json::json!({
        "kind": "session_diagnostic_bundle",
        "appVersion": env!("CARGO_PKG_VERSION"),
        "generatedAt": Utc::now().to_rfc3339(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "sessionId": session_id,
        "sessionTitle": meta.title,
        "agentSessionId": meta.agent_session_id,
        "projectId": meta.project_id,
        "projectName": project.as_ref().map(|p| p.name.clone()),
        "projectPath": project_path,
        "sessionDataMode": settings.session_data_mode,
        "agentDirFound": agent_dir.is_some(),
        "diagnosticAgentId": selected,
        "diagnosticAgentSource": if fallback.is_some() {"previous_agent"} else {"current_agent"},
        "messageCount": messages.len(),
        "hasRuntimeSnapshot": runtime_json.is_some(),
    });
    write_zip_str(&mut zip, opts, "meta.json", &pretty_json(&export_meta)?)?;

    append_terminal_diagnostics(&mut zip, opts, session_id)?;

    // ── host/session_meta.json ─────────────────────────────────────────────
    let meta_json = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    write_zip_str(
        &mut zip,
        opts,
        "host/session_meta.json",
        &store::redact_text(&meta_json),
    )?;

    // ── host/messages.json ─────────────────────────────────────────────────
    let msgs_json = serde_json::to_string_pretty(&messages).map_err(|e| e.to_string())?;
    write_zip_str(
        &mut zip,
        opts,
        "host/messages.json",
        &store::redact_text(&msgs_json),
    )?;

    // ── host/transcript.md ─────────────────────────────────────────────────
    let md = messages_to_markdown(
        &meta.title,
        project.as_ref().map(|p| p.name.as_str()),
        project_path.as_deref(),
        session_id,
        &messages,
    );
    write_zip_str(
        &mut zip,
        opts,
        "host/transcript.md",
        &store::redact_text(&md),
    )?;

    // ── host/settings.json (redacted) ──────────────────────────────────────
    if let Ok(settings_raw) = fs::read_to_string(paths::settings_file()) {
        write_zip_str(
            &mut zip,
            opts,
            "host/settings.json",
            &store::redact_settings_json(&settings_raw),
        )?;
    }

    // ── host/runtime.json (optional live process) ──────────────────────────
    if let Some(mut rt) = runtime_json {
        rt["diskAvailableBytes"] = serde_json::json!(fs2::available_space(paths::session_dir(session_id)).ok());
        write_zip_str(&mut zip, opts, "host/runtime.json", &pretty_json(&rt)?)?;
    }

    // ── host/turn_lease.json (interrupted-turn forensics) ──────────────────
    let lease_path = crate::turn_lease::lease_path(session_id);
    if lease_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&lease_path) {
            write_zip_str(
                &mut zip,
                opts,
                "host/turn_lease.json",
                &store::redact_text(&raw),
            )?;
        }
    }

    // ── host/project.json ──────────────────────────────────────────────────
    if let Some(p) = project.as_ref() {
        let safe = serde_json::json!({
            "id": p.id,
            "name": p.name,
            "path": p.path,
            "trusted": p.trusted,
            "permissionPolicy": p.permission_policy,
        });
        write_zip_str(&mut zip, opts, "host/project.json", &pretty_json(&safe)?)?;
    }

    // ── host/cli_probe.json ────────────────────────────────────────────────
    // Soft budget: probe can walk multiple candidates with --version timeouts.
    // Export must never wait unbounded — drop probe after a short wall clock.
    let probe_json = soft_cli_probe_for_export(settings.manual_cli_path.as_deref());
    write_zip_str(
        &mut zip,
        opts,
        "host/cli_probe.json",
        &pretty_json(&probe_json)?,
    )?;

    // ── logs/ — app log dir (if any) ───────────────────────────────────────
    append_app_logs(&mut zip, opts)?;

    // ── agent/ — Grok Build session trail ──────────────────────────────────
    write_zip_str(
        &mut zip,
        opts,
        "agent/agent_generations.json",
        &store::redact_text(&history.to_string()),
    )?;
    let usage = session_inference_summary(&history, |id| {
        paths::find_agent_session_dir(id, project_path.as_deref(), &settings.session_data_mode)
    });
    write_zip_str(
        &mut zip,
        opts,
        "agent/session_inference_summary.json",
        &store::redact_text(&pretty_json(&usage)?),
    )?;
    let controls = serde_json::json!({"requested":settings.token_controls,
        "maxAgentTurns":settings.max_agent_turns,
        "lastHandshake":store::agent_usage_index::last_controls(session_id,meta.agent_session_id.as_deref())});
    write_zip_str(
        &mut zip,
        opts,
        "host/token_controls.json",
        &pretty_json(&controls)?,
    )?;
    append_agent_session_files(
        &mut zip,
        opts,
        agent_dir.as_deref(),
        selected.is_some(),
        fallback,
    )?;
    if let Some(dir) = agent_dir.as_ref() {
        let note = serde_json::json!({
            "pathExists": true,
            // Path is useful for maintainers; home prefix is fine, no secrets.
            "resolvedPath": dir.display().to_string(),
        });
        write_zip_str(&mut zip, opts, "agent/resolved.json", &pretty_json(&note)?)?;
    } else {
        write_zip_str(
            &mut zip,
            opts,
            "agent/resolved.json",
            &pretty_json(&serde_json::json!({
                "pathExists": false,
                "reason": "agent session directory not found (orphan, recycled, or never connected)",
            }))?,
        )?;
    }

    let readme = format!(
        "Atlas session diagnostic bundle\n\
\n\
Session: {session_id}\n\
Title: {}\n\
Generated: {}\n\
\n\
Contents:\n\
- meta.json — export metadata (app/OS versions)\n\
- host/terminal_automation.json — recent Shell authorization events for this chat (current process only)\n\
- host/session_meta.json — App session index row\n\
- host/messages.json — full chat journal (redacted)\n\
- host/transcript.md — human-readable transcript\n\
- host/settings.json — app settings (secrets redacted)\n\
- host/runtime.json — live/parked process snapshot (if attached)\n\
- host/project.json — bound project (if any)\n\
- host/cli_probe.json — Atlas CLI discovery\n\
- logs/ — recent App log files (if present)\n\
- agent/ — Atlas CLI session trail (events, history, terminal logs)\n\
\n\
Never includes secrets.json, OS keychain material, or raw API keys.\n\
Attach this zip when reporting bugs such as early end_turn / mid-task stop.\n\
",
        meta.title,
        Utc::now().to_rfc3339()
    );
    write_zip_str(&mut zip, opts, "README.txt", &readme)?;

    zip.finish().map_err(|e| format!("finish zip: {e}"))?;
    Ok(out)
}

fn append_terminal_diagnostics(
    zip: &mut ZipWriter<fs::File>,
    opts: SimpleFileOptions,
    session_id: &str,
) -> Result<(), String> {
    let timeline = crate::terminal_automation::session_diagnostics(session_id);
    write_zip_str(zip, opts, "host/terminal_automation.json", &pretty_json(&timeline)?)
}

fn pretty_json(v: &serde_json::Value) -> Result<String, String> {
    serde_json::to_string_pretty(v).map_err(|e| e.to_string())
}

fn write_zip_str(
    zip: &mut ZipWriter<fs::File>,
    opts: SimpleFileOptions,
    name: &str,
    body: &str,
) -> Result<(), String> {
    zip.start_file(name, opts)
        .map_err(|e| format!("zip start {name}: {e}"))?;
    zip.write_all(body.as_bytes())
        .map_err(|e| format!("zip write {name}: {e}"))?;
    Ok(())
}

fn messages_to_markdown(
    title: &str,
    project_name: Option<&str>,
    project_path: Option<&str>,
    session_id: &str,
    messages: &[store::ChatMessageStored],
) -> String {
    let mut lines: Vec<String> = Vec::new();
    let t = title.trim();
    lines.push(format!("# {}", if t.is_empty() { "Untitled" } else { t }));
    lines.push(String::new());
    let mut meta_lines = Vec::new();
    if let Some(n) = project_name.filter(|s| !s.is_empty()) {
        meta_lines.push(format!("- Project: {n}"));
    }
    if let Some(p) = project_path.filter(|s| !s.is_empty()) {
        meta_lines.push(format!("- Path: {p}"));
    }
    meta_lines.push(format!("- Session: {session_id}"));
    meta_lines.push(format!("- Exported: {}", Utc::now().to_rfc3339()));
    lines.extend(meta_lines);
    lines.push(String::new());
    lines.push("---".into());
    lines.push(String::new());

    for m in messages {
        let body = m.content.trim();
        let thought = m.thought.as_deref().unwrap_or("").trim();
        if body.is_empty() && thought.is_empty() {
            continue;
        }
        if m.role == "tool" && body.is_empty() {
            continue;
        }
        let heading = match m.role.as_str() {
            "user" => "User",
            "assistant" => "Assistant",
            "tool" => "Tool",
            other => other,
        };
        lines.push(format!("## {heading}"));
        lines.push(format!("*{}*", m.created_at.to_rfc3339()));
        lines.push(String::new());
        if !thought.is_empty() {
            lines.push("<details>".into());
            lines.push("<summary>Thinking</summary>".into());
            lines.push(String::new());
            lines.push(thought.into());
            lines.push(String::new());
            lines.push("</details>".into());
            lines.push(String::new());
        }
        if !body.is_empty() {
            lines.push(body.into());
            lines.push(String::new());
        }
        if m.is_error {
            lines.push("_error marker_".into());
            lines.push(String::new());
        }
        if let Some(marker) = m.marker.as_ref() {
            lines.push(format!("_marker: {marker}_"));
            lines.push(String::new());
        }
    }
    let joined = lines.join("\n");
    let mut out = String::new();
    let mut nl = 0;
    for ch in joined.chars() {
        if ch == '\n' {
            nl += 1;
            if nl <= 2 {
                out.push(ch);
            }
        } else {
            nl = 0;
            out.push(ch);
        }
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn append_app_logs(zip: &mut ZipWriter<fs::File>, opts: SimpleFileOptions) -> Result<(), String> {
    let log_dir = paths::app_data_root().join("logs");
    if !log_dir.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<(SystemTime, PathBuf)> = fs::read_dir(&log_dir)
        .map_err(|e| format!("read logs: {e}"))?
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let modified = e.metadata().ok()?.modified().ok()?;
            Some((modified, p))
        })
        .collect();
    entries.sort_by_key(|b| std::cmp::Reverse(b.0));
    for (i, (_mtime, path)) in entries.into_iter().take(MAX_LOG_FILES).enumerate() {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("log-{i}.txt"));
        let lower = name.to_ascii_lowercase();
        if lower.contains("secret") || lower.contains("auth") || lower.contains("token") {
            continue;
        }
        let text = read_capped_text(&path, MAX_LOG_BYTES_EACH)?;
        let scrubbed = store::redact_text(&text);
        write_zip_str(zip, opts, &format!("logs/{name}"), &scrubbed)?;
    }
    Ok(())
}

const CORE: [&str; 4] = [
    "inference_summary.json",
    "usage.json",
    "signals.json",
    "events_summary.json",
];

// Cut on byte boundaries before decoding. A truncated or malformed record
// cannot turn the rest of the exported stream into invalid JSONL.
fn agent_text(path: &Path, name: &str, len: u64) -> Result<(String, usize, usize), &'static str> {
    let json = name.ends_with(".json");
    let jsonl = name.ends_with(".jsonl");
    if !json && !jsonl {
        return read_capped_text(path, MAX_AGENT_FILE_BYTES)
            .map(|s| (store::redact_text(&s), 0, 0))
            .map_err(|_| "read_failed");
    }
    if json && len > MAX_AGENT_FILE_BYTES {
        return Err("budget_exceeded");
    }
    let mut file = fs::File::open(path).map_err(|_| "read_failed")?;
    let start = len.saturating_sub(MAX_AGENT_FILE_BYTES);
    file.seek(SeekFrom::Start(start.saturating_sub(1)))
        .map_err(|_| "read_failed")?;
    let mut raw = Vec::new();
    file.take(MAX_AGENT_FILE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "read_failed")?;
    if json {
        if raw.len() as u64 != len {
            return Err("in_progress");
        }
        let text = store::redact_text(std::str::from_utf8(&raw).map_err(|_| "read_failed")?);
        serde_json::from_str::<serde_json::Value>(&text).map_err(|_| "in_progress")?;
        return Ok((text, 1, 0));
    }
    let tail = if start == 0 {
        &raw[..]
    } else {
        let offset = raw
            .iter()
            .position(|b| *b == b'\n')
            .ok_or("budget_exceeded")?;
        &raw[offset + 1..]
    };
    let mut output = String::new();
    let mut valid = 0;
    let mut invalid = 0;
    // redact_text loads the local secrets once per invocation.
    let sanitized = store::redact_text(&String::from_utf8_lossy(tail));
    for text in sanitized.lines() {
        if text.trim().is_empty() {
            continue;
        }
        if serde_json::from_str::<serde_json::Value>(text).is_err() {
            invalid += 1;
            continue;
        }
        output.push_str(text);
        output.push('\n');
        valid += 1;
    }
    Ok((output, valid, invalid))
}

fn previous_agent(history: &serde_json::Value) -> Option<&str> {
    history["history"]["bindings"].as_array()?.iter().rev()
        .filter_map(|row|row["agentSessionId"].as_str())
        .find(|id| !id.is_empty() && id.len() <= 128 &&
            id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
}

fn append_agent_session_files(
    zip: &mut ZipWriter<fs::File>,
    opts: SimpleFileOptions,
    agent_dir: Option<&Path>,
    bound: bool,
    fallback: Option<&str>,
) -> Result<(), String> {
    use serde_json::json;
    let mut files = Vec::new();
    if let Some(dir) = agent_dir {
        collect_agent_files(dir, dir, &mut files, 0)?;
    }
    let reason = match agent_dir {
        None if !bound => "no_agent_binding",
        None => "read_failed",
        Some(dir) if fs::read_dir(dir).is_err() => "read_failed",
        _ => "not_produced",
    };
    let mut entries: BTreeMap<String, serde_json::Value> = CORE
        .iter()
        .map(|name| {
            (
                name.to_string(),
                json!({"complete":false,"reason":reason,"exportBytes":0}),
            )
        })
        .collect();
    // Generate a full-range index before selecting the (possibly capped) tail.
    let has_summary = files.iter().any(|(_, _, n)| n == "events_summary.json");
    let mut total = 0u64;
    let mut count = 0;
    if !has_summary {
        if let Some((_, path, _)) = files.iter().find(|(_, _, name)| name == "events.jsonl") {
            let summary = store::redact_text(&summarize_events_jsonl(path));
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&summary) {
                write_zip_str(zip, opts, "agent/events_summary.json", &summary)?;
                total += summary.len() as u64;
                count += 1;
                entries.insert("events_summary.json".into(),json!({"source":"events.jsonl",
                    "complete":value.get("error").is_none() && value["invalidLines"]==0 && value["truncated"]!=true,
                    "exportBytes":total,"sourceBytes":fs::metadata(path).ok().map(|m|m.len()),
                    "records":value["lines"],"invalidLines":value["invalidLines"]}));
            }
        }
    }
    files.sort_by_key(|(mtime, _, name)| {
        let rank = if CORE.contains(&name.as_str()) {
            0
        } else if name.starts_with("inference_trace") || name == "events.jsonl"
            || (name.starts_with("subagents/") || name.starts_with("subagents\\"))
                && name.ends_with("progress.jsonl")
        {
            1
        } else {
            2
        };
        (rank, std::cmp::Reverse(*mtime))
    });
    let mut observed = json!({"legacyModelCalls":null, "mainAttempts":null, "childAttempts":null,
        "fromMs":null,"toMs":null,"scope":"current_agent","merge":"none"});
    let mut omitted = 0usize;
    for (_, path, rel) in files {
        let lower = rel.to_ascii_lowercase();
        if lower.contains("secret")
            || lower.contains("auth.json")
            || matches!(
                lower.as_str(),
                "manifest.json"
                    | "resolved.json"
                    | "agent_generations.json"
                    | "session_inference_summary.json"
            )
            || ![".json", ".jsonl", ".txt", ".log", ".md"]
                .iter()
                .any(|ext| lower.ends_with(ext))
        {
            continue;
        }
        let name = rel.replace('\\', "/");
        let len = fs::metadata(&path).ok().map(|m| m.len());
        let result = if count >= MAX_AGENT_FILES - 2 || total >= MAX_AGENT_TOTAL_BYTES - 65536 {
            Err("budget_exceeded")
        } else {
            len.ok_or("read_failed")
                .and_then(|n| agent_text(&path, &lower, n))
        };
        let (text, valid, invalid) = match result {
            Ok((text, v, i))
                if total + text.len() as u64 <= MAX_AGENT_TOTAL_BYTES - 65536
                    && text.len() as u64 <= MAX_AGENT_FILE_BYTES =>
            {
                (text, v, i)
            }
            other => {
                omitted += 1;
                if CORE.contains(&name.as_str())
                    || name == "events.jsonl"
                    || name.starts_with("inference_trace") && entries.len() < 32
                {
                    entries.insert(
                        name,
                        json!({"sourceBytes":len,"exportBytes":0,"complete":false,
                        "reason":other.err().unwrap_or("budget_exceeded")}),
                    );
                }
                continue;
            }
        };
        if matches!(name.as_str(), "usage.json" | "inference_summary.json") {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                if name == "usage.json" {
                    observed["legacyModelCalls"] = json!(value["session"]["modelCalls"].as_u64());
                } else if value["schemaVersion"] == 1 {
                    observed["mainAttempts"] =
                        json!(value["byPurpose"]["main"]["attempts"].as_u64());
                    observed["childAttempts"] =
                        json!(value["byPurpose"]["subagent"]["attempts"].as_u64());
                    observed["fromMs"] = json!(value["firstMs"].as_i64());
                    observed["toMs"] = json!(value["lastMs"].as_i64());
                    observed["incomplete"] = json!(value["incomplete"].as_bool());
                }
            }
        }
        write_zip_str(zip, opts, &format!("agent/{name}"), &text)?;
        let capped = len.unwrap_or_default() > MAX_AGENT_FILE_BYTES;
        entries.insert(name,json!({"sourceBytes":len,"exportBytes":text.len(),
            "records":valid,"invalidLines":invalid,"complete":!capped && invalid==0,
            "reason":if capped{Some("budget_exceeded")}else if invalid>0{Some("in_progress")}else{None}}));
        total += text.len() as u64;
        count += 1;
    }
    let manifest = json!({"schemaVersion":1,
        "source":if fallback.is_some() {"previous_agent"} else {"current_agent"},
        "previousAgentId":fallback,"files":entries,
        "coverage":if entries["inference_summary.json"]["complete"]==true{"partial"}else{"unknown"},
        "observed":observed,"omittedFiles":omitted,"exportBytes":total,"history":"agent_generations.json"});
    write_zip_str(zip, opts, "agent/manifest.json", &pretty_json(&manifest)?)
}

fn collect_agent_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(SystemTime, PathBuf, String)>,
    depth: usize,
) -> Result<(), String> {
    if depth > 4 {
        return Ok(());
    }
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(()),
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            collect_agent_files(root, &path, out, depth + 1)?;
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| {
                path.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file")
                    .to_string()
            });
        let modified = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        out.push((modified, path, rel));
    }
    Ok(())
}

/// Wipe App-owned data under the data root. Does not touch ~/.grok (CLI home).
///
/// `keep_secrets`: when true, leave secrets.json, OS keychain app secrets, and accounts/ in place.
pub fn reset_app_data(keep_secrets: bool) -> Result<serde_json::Value, String> {
    let root = paths::app_data_root();
    if !root.exists() {
        let _ = paths::ensure_app_dirs();
        return Ok(serde_json::json!({
            "ok": true,
            "dataRoot": root.display().to_string(),
            "removed": [],
            "keptSecrets": keep_secrets,
        }));
    }

    let mut removed: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    // Directories that always go
    for name in [
        "sessions",
        "projects",
        "attachments",
        "logs",
        "agent-home",
        "skin-presets",
        "skin-catalog-cache",
    ] {
        let p = root.join(name);
        if p.exists() {
            match remove_dir_all_retry(&p) {
                Ok(()) => removed.push(name.into()),
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
    }

    if !keep_secrets {
        let accounts = root.join("accounts");
        if accounts.exists() {
            match fs::remove_dir_all(&accounts) {
                Ok(()) => removed.push("accounts".into()),
                Err(e) => errors.push(format!("accounts: {e}")),
            }
        }
    }

    // Index / config files
    let files = vec![
        "projects.json",
        "sessions_index.json",
        "automations.json",
        "settings.json",
        "extensions.json",
    ];
    if !keep_secrets {
        // Wipe OS keychain entries + secrets.json (no-op parts when missing).
        match crate::secrets::wipe_all_secrets() {
            Ok(()) => {
                removed.push("secrets.json".into());
                removed.push("keychain:app-secrets".into());
            }
            Err(e) => errors.push(format!("secrets wipe: {e}")),
        }
    }
    for name in files {
        let p = root.join(name);
        if p.is_file() {
            match fs::remove_file(&p) {
                Ok(()) => removed.push(name.into()),
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
    }

    // Recreate empty skeleton so the next boot works
    paths::ensure_app_dirs().map_err(|e| format!("recreate dirs: {e}"))?;

    if !errors.is_empty() {
        return Err(format!("Reset partially failed: {}", errors.join("; ")));
    }

    Ok(serde_json::json!({
        "ok": true,
        "dataRoot": root.display().to_string(),
        "removed": removed,
        "keptSecrets": keep_secrets,
    }))
}

/// `skin_presets_dir()` / `ensure_app_dirs()` eagerly `create_dir_all` staging.
/// Parallel tests can recreate the tree while reset is deleting it (Linux ENOTEMPTY).
fn remove_dir_all_retry(p: &std::path::Path) -> std::io::Result<()> {
    let mut last = None;
    for _ in 0..8 {
        match fs::remove_dir_all(p) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
    }
    Err(last.unwrap())
}

#[cfg(test)]
mod usage_export {
    use super::*;
    #[test]
    fn terminal_events_export_is_chat_scoped_and_survives_close() {
        use crate::terminal_automation::{close, register, JumpProfile};
        let chat = uuid::Uuid::new_v4().to_string();
        let sid = uuid::Uuid::new_v4().to_string();
        let profile = JumpProfile {
            user: "private-user".into(),
            host: "private-host".into(),
            port: 22,
            legacy_host_key: false,
            key_path: None,
            ssh_alias: None,
        };
        register(&sid, "main".into(), chat.clone(), &profile);
        close(&sid);
        assert_eq!(
            crate::terminal_automation::session_diagnostics("different-chat")["events"],
            serde_json::json!([])
        );
        let path = std::env::temp_dir().join(format!("{}.zip", uuid::Uuid::new_v4()));
        let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
        append_terminal_diagnostics(&mut zip, SimpleFileOptions::default(), &chat).unwrap();
        drop(zip.finish().unwrap());
        let mut archive = zip::ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        let json: serde_json::Value = serde_json::from_reader(
            archive.by_name("host/terminal_automation.json").unwrap()
        ).unwrap();
        let events = &json["events"];
        assert_eq!(events[0]["event"], "PTY_OPENED");
        assert_eq!(events[1]["event"], "PTY_CLOSED");
        assert_eq!(events[0]["terminal"], events[1]["terminal"]);
        assert_ne!(events[0]["terminal"], sid);
        assert!(!json.to_string().contains("private-"));
        drop(archive);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn r11_missing_binding_uses_only_the_last_valid_generation() {
        let history=serde_json::json!({"history":{"bindings":[{"agentSessionId":"first"},
            {"agentSessionId":"last"},{"agentSessionId":"../untrusted"},{"agentSessionId":null}]}});
        let fallback=previous_agent(&history);
        assert_eq!(fallback,Some("last"));
        assert!(previous_agent(&serde_json::json!({})).is_none());
        let path=std::env::temp_dir().join(format!("{}.zip",uuid::Uuid::new_v4()));
        let mut zip=ZipWriter::new(fs::File::create(&path).unwrap());
        append_agent_session_files(&mut zip,SimpleFileOptions::default(),None,true,fallback).unwrap();
        drop(zip.finish().unwrap());
        let mut archive=zip::ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        let manifest:serde_json::Value=serde_json::from_reader(archive.by_name("agent/manifest.json").unwrap()).unwrap();
        assert_eq!(manifest["source"],"previous_agent");
        assert_eq!(manifest["previousAgentId"],"last");
        drop(archive);
        let _=fs::remove_file(path);
    }

    #[test]
    fn usage_wins_over_newer_logs_and_handles_partial_jsonl() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("usage.json"), r#"{"session":{"modelCalls":92}}"#).unwrap();
        fs::write(
            dir.join("signals.json"),
            "x".repeat(MAX_AGENT_FILE_BYTES as usize + 1),
        )
        .unwrap();
        let line = format!(
            "{}\n{}\n{{",
            "文".repeat(300_000),
            r#"{"type":"turn_started"}"#
        );
        fs::write(dir.join("events.jsonl"), line).unwrap();
        let child = dir.join("subagents").join("child");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("progress.jsonl"), r#"{"toolCalls":192,"toolFailures":13}"#).unwrap();
        for i in 0..28 {
            fs::write(dir.join(format!("{i}.txt")), "test").unwrap();
        }
        let out = dir.join("test.zip");
        let mut zip = ZipWriter::new(fs::File::create(&out).unwrap());
        append_agent_session_files(&mut zip, SimpleFileOptions::default(), Some(&dir), true, None)
            .unwrap();
        drop(zip.finish().unwrap());
        let mut archive = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
        let mut read = |name: &str| -> serde_json::Value {
            serde_json::from_reader(archive.by_name(name).unwrap()).unwrap()
        };
        let manifest = read("agent/manifest.json");
        assert_eq!(
            manifest["files"]["signals.json"]["reason"],
            "budget_exceeded"
        );
        assert_eq!(
            manifest["files"]["inference_summary.json"]["reason"],
            "not_produced"
        );
        assert_eq!(manifest["files"]["events.jsonl"]["invalidLines"], 1);
        assert_eq!(read("agent/usage.json")["session"]["modelCalls"], 92);
        assert_eq!(manifest["observed"]["legacyModelCalls"], 92);
        assert_eq!(read("agent/events_summary.json")["turnStarted"], 1);
        assert_eq!(read("agent/events.jsonl")["type"], "turn_started");
        assert_eq!(read("agent/subagents/child/progress.jsonl")["toolCalls"], 192);
        drop(archive);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
#[path = "support_bundle_tests.rs"]
mod tests;
