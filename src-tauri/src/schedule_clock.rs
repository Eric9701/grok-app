//! Local wall-clock slots shared by chat automations and the wiki session schedule.
//!
//! A slot is `daily`, `weekly`, `weekdays`, or `once`, plus `HH:MM`. The next
//! slot is always strictly after `after`. Nothing here starts a process.

use chrono::{DateTime, Datelike, Duration, Local, Utc, Weekday};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallClock {
    pub frequency: String,
    pub time: String,
    pub weekdays: Vec<u8>,
}

pub fn parse_hhmm(text: &str) -> Option<(u32, u32)> {
    let parts: Vec<_> = text.trim().split(':').collect();
    if parts.len() < 2 {
        return None;
    }
    let hour: u32 = parts[0].parse().ok()?;
    let minute: u32 = parts[1].parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some((hour, minute))
}

/// Due when enabled and `next_run_at` is at or before `now`.
///
/// A missing `next_run_at` is due only when the wall clock fell inside the
/// last 90 seconds, so a fresh row does not fire the moment it is saved.
pub fn is_slot_due(
    enabled: bool,
    next_run_at: Option<DateTime<Utc>>,
    clock: &WallClock,
    now: DateTime<Utc>,
) -> bool {
    if !enabled {
        return false;
    }
    if let Some(next) = next_run_at {
        return next <= now;
    }
    if let Some(next) = compute_next_run_at(clock, now - Duration::seconds(90)) {
        let age = now.signed_duration_since(next);
        return age.num_seconds() >= 0 && age.num_seconds() < 90;
    }
    false
}

/// Next local occurrence. `once` uses the same search as `daily`; the caller
/// turns the switch off after that run.
pub fn compute_next_run_at(clock: &WallClock, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (hour, minute) = parse_hhmm(&clock.time)?;
    let local_after = after.with_timezone(&Local);
    let freq = clock.frequency.to_ascii_lowercase();
    for day_offset in 0..14 {
        let day = local_after.date_naive() + Duration::days(day_offset);
        let candidate = day
            .and_hms_opt(hour, minute, 0)?
            .and_local_timezone(Local)
            .single()?;
        if candidate <= local_after {
            continue;
        }
        let ok = match freq.as_str() {
            "once" | "daily" => true,
            "weekdays" => matches!(
                candidate.weekday(),
                Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu | Weekday::Fri
            ),
            "weekly" => {
                clock.weekdays.is_empty()
                    || clock.weekdays.contains(&weekday_to_js(candidate.weekday()))
            }
            _ => true,
        };
        if ok {
            return Some(candidate.with_timezone(&Utc));
        }
    }
    None
}

pub fn weekday_to_js(weekday: Weekday) -> u8 {
    match weekday {
        Weekday::Sun => 0,
        Weekday::Mon => 1,
        Weekday::Tue => 2,
        Weekday::Wed => 3,
        Weekday::Thu => 4,
        Weekday::Fri => 5,
        Weekday::Sat => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(frequency: &str, time: &str, weekdays: Vec<u8>) -> WallClock {
        WallClock {
            frequency: frequency.into(),
            time: time.into(),
            weekdays,
        }
    }

    #[test]
    fn parse_hhmm_ok() {
        assert_eq!(parse_hhmm("09:30"), Some((9, 30)));
        assert_eq!(parse_hhmm("23:59"), Some((23, 59)));
        assert!(parse_hhmm("25:00").is_none());
        assert!(parse_hhmm("bad").is_none());
    }

    #[test]
    fn daily_slot_is_in_the_future() {
        let after = Utc::now() - Duration::minutes(5);
        let next = compute_next_run_at(&clock("daily", "23:59", vec![]), after).expect("next");
        assert!(next > after);
    }

    #[test]
    fn weekdays_skip_saturday_and_sunday() {
        let after = Utc::now() - Duration::minutes(1);
        let next = compute_next_run_at(&clock("weekdays", "00:00", vec![]), after).expect("next");
        let day = next.with_timezone(&Local).weekday();
        assert!(matches!(
            day,
            Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu | Weekday::Fri
        ));
    }

    #[test]
    fn weekly_lands_on_the_selected_js_weekday() {
        let after = Utc::now() - Duration::minutes(1);
        let next = compute_next_run_at(&clock("weekly", "00:00", vec![1]), after).expect("next");
        assert_eq!(weekday_to_js(next.with_timezone(&Local).weekday()), 1);
    }

    #[test]
    fn past_next_run_is_due_once() {
        let now = Utc::now();
        let slot = clock("daily", "09:00", vec![]);
        assert!(is_slot_due(
            true,
            Some(now - Duration::minutes(5)),
            &slot,
            now
        ));
        assert!(!is_slot_due(
            true,
            Some(now + Duration::hours(2)),
            &slot,
            now
        ));
        assert!(!is_slot_due(
            false,
            Some(now - Duration::minutes(5)),
            &slot,
            now
        ));
    }
}
