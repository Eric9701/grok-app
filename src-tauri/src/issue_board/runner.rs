//! Claim loop. It does not spawn a CLI; the host supplies a `TaskExecutor`.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use tauri::{AppHandle, Emitter};

use super::api;
use super::db::with_db;
use super::model::{RunNotice, RunSpec};
use super::policy::RunEndKind;

pub const RUN_FINISHED_EVENT: &str = "issue-board://run-finished";

static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn bind_app(app: AppHandle) {
    let _ = APP.set(app);
}

fn emit_run_notice(notice: &RunNotice) {
    let Some(app) = APP.get() else {
        return;
    };
    let _ = app.emit(RUN_FINISHED_EVENT, notice);
}

pub trait TaskExecutor: Send + Sync {
    fn start(&self, spec: RunSpec) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
    fn cancel(&self, run_id: &str);
}

static EXEC: OnceLock<Arc<dyn TaskExecutor>> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn request_cancel(run_id: &str) {
    if let Some(exec) = EXEC.get() {
        exec.cancel(run_id);
    }
}

pub fn start(exec: Arc<dyn TaskExecutor>) {
    let _ = EXEC.set(Arc::clone(&exec));
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = with_db(|conn| api::fail_restored(conn));
    tauri::async_runtime::spawn(async move {
        loop {
            if !crate::feature_mask::issue_board_allowed() {
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                continue;
            }
            let batch = with_db(|conn| api::claim_available(conn)).unwrap_or_default();
            if batch.is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                continue;
            }
            for spec in batch {
                let exec = Arc::clone(&exec);
                let run_id = spec.run_id.clone();
                tokio::spawn(async move {
                    let _ = with_db(|conn| api::mark_running(conn, &run_id));
                    let end = match exec.start(spec).await {
                        Ok(()) => (RunEndKind::Completed, String::new(), String::new()),
                        Err(err) => classify(&err),
                    };
                    if let Ok(Some(notice)) =
                        with_db(|conn| api::finish_run(conn, &run_id, end.0, &end.1, &end.2))
                    {
                        emit_run_notice(&notice);
                    }
                });
            }
        }
    });
}

fn classify(err: &str) -> (RunEndKind, String, String) {
    let (code, message) = err.split_once('\t').unwrap_or((err, err));
    if code == "cancelled" {
        return (RunEndKind::Cancelled, "cancelled".into(), message.into());
    }
    let reason = match code {
        "cwd_untrusted" | "runtime_missing" | "model_rejected" | "prompt_failed"
        | "host_restarted" => code,
        _ => "prompt_failed",
    };
    (RunEndKind::Failed, reason.into(), message.into())
}

pub fn fail(code: &str, message: &str) -> String {
    format!("{code}\t{message}")
}
