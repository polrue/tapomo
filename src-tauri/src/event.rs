//! Yearly events. «Reto de Navidad»: earn [`GOAL_XP`] XP between 1 and 24 December (local date, any year)
//! and that year's Christmas clothing is yours for ever. Missed = lost; nothing is shown outside the
//! window to those who do not own it.
//!
//! Event XP is the sum of `xp_events` from the day this install first saw that year's window (stored in
//! `event_navidad_from_<year>`) to the 24th: XP earned before the event reached the user does not count,
//! so nobody gets the clothing «for free» on the first open (Pol, 2026-12-14).
//! Owned years live in the `event_navidad` setting as a comma list (`2026,2027`).

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde::Serialize;

use crate::db;

/// XP to earn inside the window.
pub const GOAL_XP: i64 = 300;
const KEY: &str = "event_navidad";

/// Day number (days since 1970-01-01) of a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Year of a day number.
pub fn year_of_day(day: i64) -> i64 {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let m = (5 * doy + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    yoe + era * 400 + i64::from(month <= 2)
}

/// First and last day (inclusive) of the window of `year`.
pub fn window(year: i64) -> (i64, i64) {
    (days_from_civil(year, 12, 1), days_from_civil(year, 12, 24))
}

/// Today's day number. In debug builds `TAPOMO_FAKE_TODAY=YYYY-MM-DD` overrides it (testing aid).
fn today(conn: &Connection) -> rusqlite::Result<i64> {
    #[cfg(debug_assertions)]
    if let Some(d) = std::env::var("TAPOMO_FAKE_TODAY").ok().and_then(|v| {
        let mut p = v.trim().split('-').map(|n| n.parse::<i64>().ok());
        Some(days_from_civil(p.next()??, p.next()??, p.next()??))
    }) {
        return Ok(d);
    }
    db::today_day(conn)
}

fn owned_years(conn: &Connection) -> rusqlite::Result<Vec<i64>> {
    let mut v: Vec<i64> = db::get_raw(conn, KEY)?.unwrap_or_default().split(',').filter_map(|s| s.trim().parse().ok()).collect();
    v.sort_unstable();
    v.dedup();
    Ok(v)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct EventState {
    pub id: &'static str,
    pub year: i64,
    /// Today is inside the window.
    pub active: bool,
    pub goal: i64,
    /// Event XP of this year's window (capped at nothing: may exceed the goal).
    pub xp: i64,
    /// This year's clothing is owned.
    pub done: bool,
    pub owned: Vec<i64>,
    /// Last day of the window (day number).
    pub ends_day: i64,
    /// Best event XP reached per year (kept for ever): the wardrobe unlocks each item at its own threshold.
    pub earned: BTreeMap<i64, i64>,
}

const XP_PREFIX: &str = "event_navidad_xp_";

fn earned_years(conn: &Connection) -> rusqlite::Result<BTreeMap<i64, i64>> {
    let mut st = conn.prepare("SELECT key, value FROM settings WHERE key LIKE 'event_navidad_xp_%'")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut m = BTreeMap::new();
    for row in rows {
        let (k, v) = row?;
        if let (Ok(y), Ok(x)) = (k[XP_PREFIX.len()..].parse::<i64>(), v.trim().parse::<i64>()) {
            m.insert(y, x);
        }
    }
    Ok(m)
}

/// What a check changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    None,
    /// The event XP grew (an item may have unlocked).
    Progress,
    /// The goal was reached just now.
    Unlocked,
}

/// State on `today`; while the window is open it keeps the best event XP of the year and unlocks the year when
/// the goal is reached.
fn check_on(conn: &Connection, today: i64) -> rusqlite::Result<(EventState, Change)> {
    let year = year_of_day(today);
    let (from, to) = window(year);
    let active = (from..=to).contains(&today);
    let from_key = format!("{KEY}_from_{year}");
    let seen = db::get_raw(conn, &from_key)?.and_then(|v| v.trim().parse::<i64>().ok());
    if seen.is_none() {
        // A year owned without a start day was unlocked by a 1.2.0 test build that counted XP since 1 December:
        // take it back so the challenge starts from zero.
        let mut owned = owned_years(conn)?;
        if owned.contains(&year) {
            owned.retain(|y| *y != year);
            let list: Vec<String> = owned.iter().map(i64::to_string).collect();
            db::set_raw(conn, KEY, &list.join(","))?;
        }
    }
    let start = match seen {
        Some(d) => d.max(from),
        None if active => {
            db::set_raw(conn, &from_key, &today.to_string())?;
            today
        }
        None => to + 1, // never saw this year's window: nothing counts
    };
    let from = start;
    let xp: i64 = conn.query_row("SELECT COALESCE(SUM(amount), 0) FROM xp_events WHERE day >= ?1 AND day <= ?2 AND kind <> 'retro' AND kind NOT LIKE 'badge:%'", [from, to], |r| r.get(0))?;
    let mut owned = owned_years(conn)?;
    let mut change = Change::None;
    if active {
        let key = format!("{XP_PREFIX}{year}");
        let best = db::get_raw(conn, &key)?.and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
        if xp > best {
            db::set_raw(conn, &key, &xp.to_string())?;
            change = Change::Progress;
        }
    }
    if active && xp >= GOAL_XP && !owned.contains(&year) {
        owned.push(year);
        owned.sort_unstable();
        let list: Vec<String> = owned.iter().map(i64::to_string).collect();
        db::set_raw(conn, KEY, &list.join(","))?;
        change = Change::Unlocked;
    }
    let done = owned.contains(&year);
    let earned = earned_years(conn)?;
    Ok((EventState { id: "navidad", year, active, goal: GOAL_XP, xp, done, owned, ends_day: to, earned }, change))
}

/// Reads the state of the event today, keeping progress and unlocking it when due.
pub fn check(conn: &Connection) -> rusqlite::Result<(EventState, Change)> {
    check_on(conn, today(conn)?)
}

pub fn state(conn: &Connection) -> rusqlite::Result<EventState> {
    check(conn).map(|(s, _)| s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("tapomo-event-{}-{n}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        db::open(&path).unwrap()
    }

    fn day(y: i64, m: i64, d: i64) -> i64 {
        days_from_civil(y, m, d)
    }

    fn seen(c: &Connection, d: i64) {
        db::set_raw(c, &format!("{KEY}_from_{}", year_of_day(d)), &d.to_string()).unwrap();
    }

    fn xp(c: &Connection, d: i64, kind: &str, amount: i64) {
        c.execute("INSERT INTO xp_events(ts, day, kind, amount) VALUES (0, ?1, ?2, ?3)", rusqlite::params![d, kind, amount]).unwrap();
    }

    #[test]
    fn civil_dates_round_trip() {
        assert_eq!(day(1970, 1, 1), 0);
        assert_eq!(year_of_day(day(2026, 12, 24)), 2026);
        assert_eq!(year_of_day(day(2026, 12, 31)), 2026);
        assert_eq!(year_of_day(day(2027, 1, 1)), 2027);
    }

    #[test]
    fn window_boundaries() {
        let c = mem();
        let active = |d| check_on(&c, d).unwrap().0.active;
        assert!(!active(day(2026, 11, 30)));
        assert!(active(day(2026, 12, 1)));
        assert!(active(day(2026, 12, 24)));
        assert!(!active(day(2026, 12, 25)));
        assert!(active(day(2027, 12, 10))); // year-agnostic
    }

    #[test]
    fn only_window_xp_counts() {
        let c = mem();
        seen(&c, day(2026, 12, 1));
        xp(&c, day(2026, 11, 30), "typing", 300); // before
        xp(&c, day(2026, 12, 25), "typing", 300); // after
        xp(&c, day(2025, 12, 5), "typing", 300); // last year
        xp(&c, day(2026, 12, 1), "typing", 150);
        xp(&c, day(2026, 12, 24), "goal", 100);
        let (s, ch) = check_on(&c, day(2026, 12, 24)).unwrap();
        assert_eq!(s.xp, 250);
        assert!(!s.done && ch != Change::Unlocked);
        assert_eq!(s.goal, 300);
        assert_eq!(s.ends_day, day(2026, 12, 24));
    }

    #[test]
    fn unlocks_once_and_is_kept_after_the_window() {
        let c = mem();
        seen(&c, day(2026, 12, 3));
        xp(&c, day(2026, 12, 3), "typing", 250);
        xp(&c, day(2026, 12, 4), "typing", 150);
        let (s, ch) = check_on(&c, day(2026, 12, 4)).unwrap();
        assert!(s.done && ch == Change::Unlocked);
        assert_eq!(s.owned, vec![2026]);
        let (s, ch) = check_on(&c, day(2026, 12, 5)).unwrap();
        assert!(s.done && ch != Change::Unlocked);
        assert_eq!(db::get_raw(&c, KEY).unwrap().as_deref(), Some("2026"));
        // After the window: no longer active, still owned; the next year starts fresh.
        let (s, ch) = check_on(&c, day(2026, 12, 26)).unwrap();
        assert!(!s.active && s.done && ch != Change::Unlocked);
        assert_eq!(s.owned, vec![2026]);
        seen(&c, day(2027, 12, 2));
        let (s, _) = check_on(&c, day(2027, 12, 2)).unwrap();
        assert!(s.active && !s.done && s.xp == 0);
        assert_eq!(s.owned, vec![2026]);
    }

    #[test]
    fn xp_before_the_first_open_does_not_count() {
        let c = mem();
        xp(&c, day(2026, 12, 2), "typing", 900); // typed before getting the event version
        let (s, ch) = check_on(&c, day(2026, 12, 14)).unwrap(); // first open: starts counting today
        assert!(!s.done && ch != Change::Unlocked && s.xp == 0);
        xp(&c, day(2026, 12, 14), "typing", 250);
        xp(&c, day(2026, 12, 15), "typing", 150);
        let (s, ch) = check_on(&c, day(2026, 12, 15)).unwrap();
        assert!(s.done && ch == Change::Unlocked && s.xp == 400);
    }

    #[test]
    fn a_test_build_unlock_without_start_day_is_taken_back() {
        let c = mem();
        db::set_raw(&c, KEY, "2026").unwrap();
        xp(&c, day(2026, 12, 2), "typing", 900);
        let (s, _) = check_on(&c, day(2026, 12, 14)).unwrap();
        assert!(!s.done && s.xp == 0 && s.owned.is_empty());
    }

    #[test]
    fn best_xp_is_kept_per_year_after_the_window() {
        let c = mem();
        seen(&c, day(2026, 12, 20));
        xp(&c, day(2026, 12, 20), "typing", 140);
        let (s, ch) = check_on(&c, day(2026, 12, 20)).unwrap();
        assert_eq!(ch, Change::Progress);
        assert_eq!(s.earned.get(&2026), Some(&140));
        let (_, ch) = check_on(&c, day(2026, 12, 20)).unwrap();
        assert_eq!(ch, Change::None);
        let (s, _) = check_on(&c, day(2027, 1, 3)).unwrap();
        assert!(!s.done && s.earned.get(&2026) == Some(&140)); // partial items stay
    }

    #[test]
    fn opened_after_the_window_counts_nothing() {
        let c = mem();
        xp(&c, day(2026, 12, 20), "typing", 900);
        let (s, _) = check_on(&c, day(2026, 12, 26)).unwrap();
        assert!(!s.done && s.xp == 0);
    }

    #[test]
    fn nothing_unlocks_outside_the_window() {
        let c = mem();
        seen(&c, day(2026, 12, 20));
        xp(&c, day(2026, 12, 20), "typing", 500);
        let (s, ch) = check_on(&c, day(2026, 12, 25)).unwrap();
        assert!(!s.done && ch != Change::Unlocked && s.owned.is_empty()); // missed = lost
    }
}
