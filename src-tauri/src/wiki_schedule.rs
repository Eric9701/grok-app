//! Timed import of selected agent sessions into the agent-default knowledge base.
//!
//! The loop runs while this process is alive, including when the window is in
//! the tray. Quitting the app pauses it. The next launch runs one overdue slot.
//! A chat automation is not created, and `--fire-due-schedules` does not run this.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use tauri::AppHandle;

use crate::schedule_clock::{self, WallClock};
use crate::store::{self, WikiSessionSchedule};

const TICK: Duration = Duration::from_secs(30);
const BOOT_DELAY: Duration = Duration::from_secs(12);

static STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleTick {
    Idle,
    FeatureOff,
    Busy,
    NoLibrary,
    Run,
}

pub struct TickInput {
    pub feature_on: bool,
    pub enabled: bool,
    pub next_run_at: Option<DateTime<Utc>>,
    pub frequency: String,
    pub time: String,
    pub weekdays: Vec<u8>,
    pub has_library: bool,
    pub busy: bool,
    pub now: DateTime<Utc>,
}

pub fn start(app: AppHandle) {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let _ = store::update_wiki_session_schedule(|row| {
            if row.last_status == "running" {
                row.last_status = "error".into();
                row.last_error = "wiki_schedule_interrupted".into();
            }
        });
        tokio::time::sleep(BOOT_DELAY).await;
        loop {
            let app = app.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || tick(&app)).await;
            tokio::time::sleep(TICK).await;
        }
    });
}

pub fn decide_tick(input: &TickInput) -> ScheduleTick {
    if !input.feature_on {
        return ScheduleTick::FeatureOff;
    }
    let clock = WallClock {
        frequency: input.frequency.clone(),
        time: input.time.clone(),
        weekdays: input.weekdays.clone(),
    };
    if !schedule_clock::is_slot_due(input.enabled, input.next_run_at, &clock, input.now) {
        return ScheduleTick::Idle;
    }
    if input.busy {
        return ScheduleTick::Busy;
    }
    if !input.has_library {
        return ScheduleTick::NoLibrary;
    }
    ScheduleTick::Run
}

/// Push the next slot as the run starts. `once` turns the switch off.
pub fn schedule_after_claim(
    schedule: &WikiSessionSchedule,
    now: DateTime<Utc>,
) -> WikiSessionSchedule {
    let mut next = schedule.clone();
    let clock = WallClock {
        frequency: next.frequency.clone(),
        time: next.time.clone(),
        weekdays: next.weekdays.clone(),
    };
    if next.frequency.eq_ignore_ascii_case("once") {
        next.enabled = false;
        next.next_run_at = None;
    } else {
        next.next_run_at =
            schedule_clock::compute_next_run_at(&clock, now + ChronoDuration::minutes(1));
    }
    next.last_run_at = Some(now);
    next.last_status = "running".into();
    next.last_error.clear();
    next
}

fn tick(app: &AppHandle) {
    let now = Utc::now();
    let settings = store::load_settings();
    let schedule = settings.wiki_session_schedule.clone();
    let library = agent_default_library(&settings);
    let decision = decide_tick(&TickInput {
        feature_on: crate::feature_mask::wiki_allowed(),
        enabled: schedule.enabled,
        next_run_at: schedule.next_run_at,
        frequency: schedule.frequency.clone(),
        time: schedule.time.clone(),
        weekdays: schedule.weekdays.clone(),
        has_library: library.is_some(),
        busy: library.as_deref().is_some_and(crate::wiki::ingest_busy),
        now,
    });
    match decision {
        ScheduleTick::Idle | ScheduleTick::FeatureOff | ScheduleTick::Busy => {}
        ScheduleTick::NoLibrary => {
            let _ = store::update_wiki_session_schedule(|row| {
                if !row.enabled {
                    return;
                }
                *row = schedule_after_claim(row, now);
                row.last_status = "error".into();
                row.last_error = "wiki_schedule_no_library".into();
            });
        }
        ScheduleTick::Run => {
            let Some(project) = library else {
                return;
            };
            let Ok(_guard) = crate::wiki::try_acquire_ingest(&project) else {
                return;
            };
            if !claim(now) {
                return;
            }
            execute(app, &project);
        }
    }
}

fn claim(now: DateTime<Utc>) -> bool {
    let mut claimed = false;
    let saved = store::update_wiki_session_schedule(|row| {
        if !row.enabled {
            return;
        }
        *row = schedule_after_claim(row, now);
        claimed = true;
    });
    saved.is_ok() && claimed
}

fn execute(app: &AppHandle, project: &str) {
    let synced = match crate::wiki::sync_scheduled_sessions(Path::new(project)) {
        Ok(synced) => synced,
        Err(err) => {
            let _ = finish("error", &err);
            return;
        }
    };
    if synced.rollups.is_empty() {
        let _ = finish("empty", "");
        return;
    }
    let mut errors = Vec::new();
    for rollup in synced.rollups {
        if let Err(err) = crate::wiki::run_ingest_with_cli(app, project, &rollup, None, false) {
            errors.push(err);
        }
    }
    if errors.is_empty() {
        let _ = finish("ok", "");
    } else {
        let _ = finish("error", &errors.join("\n"));
    }
}

fn finish(status: &str, error: &str) -> Result<(), String> {
    let error: String = error
        .chars()
        .filter(|ch| !ch.is_control() || *ch == '\n')
        .take(500)
        .collect();
    store::update_wiki_session_schedule(|row| {
        row.last_status = status.to_string();
        row.last_error = error;
    })
}

fn agent_default_library(settings: &store::AppSettings) -> Option<String> {
    settings
        .wiki_libraries
        .iter()
        .find(|library| library.agent_default)
        .map(|library| library.path.trim().to_string())
        .filter(|path| !path.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn input(now: DateTime<Utc>) -> TickInput {
        TickInput {
            feature_on: true,
            enabled: true,
            next_run_at: Some(now - ChronoDuration::minutes(5)),
            frequency: "daily".into(),
            time: "09:00".into(),
            weekdays: vec![],
            has_library: true,
            busy: false,
            now,
        }
    }

    #[test]
    fn overdue_slot_runs_once_then_waits() {
        let now = Utc.with_ymd_and_hms(2026, 12, 4, 2, 0, 0).unwrap();
        assert_eq!(decide_tick(&input(now)), ScheduleTick::Run);
        let mut schedule = WikiSessionSchedule {
            enabled: true,
            frequency: "daily".into(),
            time: "09:00".into(),
            ..WikiSessionSchedule::default()
        };
        schedule = schedule_after_claim(&schedule, now);
        assert!(schedule.next_run_at.is_some_and(|next| next > now));
        let mut later = input(now);
        later.next_run_at = schedule.next_run_at;
        assert_eq!(decide_tick(&later), ScheduleTick::Idle);
    }

    #[test]
    fn closed_switch_feature_bit_busy_and_missing_library_do_not_run() {
        let now = Utc::now();
        let mut row = input(now);
        row.enabled = false;
        assert_eq!(decide_tick(&row), ScheduleTick::Idle);
        row = input(now);
        row.feature_on = false;
        assert_eq!(decide_tick(&row), ScheduleTick::FeatureOff);
        row = input(now);
        row.busy = true;
        assert_eq!(decide_tick(&row), ScheduleTick::Busy);
        row = input(now);
        row.has_library = false;
        row.busy = false;
        assert_eq!(decide_tick(&row), ScheduleTick::NoLibrary);
    }

    #[test]
    fn once_turns_the_switch_off() {
        let now = Utc::now();
        let schedule = WikiSessionSchedule {
            enabled: true,
            frequency: "once".into(),
            time: "09:00".into(),
            ..WikiSessionSchedule::default()
        };
        let next = schedule_after_claim(&schedule, now);
        assert!(!next.enabled);
        assert!(next.next_run_at.is_none());
        assert_eq!(next.last_status, "running");
    }
}
