//! Typing lessons (0.4): results, per-key stats (lesson text only) and lesson XP.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tapomo_core::lessons as core;

use crate::db;

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Per-key counts from one lesson. `key` is a character of OUR lesson text, never the user's own typing.
#[derive(Debug, Deserialize)]
pub struct KeyCount {
    pub key: String,
    pub hits: u32,
    pub misses: u32,
    /// Total time to type this key correctly, in ms (for the average).
    pub ms: u64,
}

/// Per-pair counts from one lesson: `pair` is two consecutive letters of OUR lesson text.
#[derive(Debug, Deserialize)]
pub struct PairCount {
    pub pair: String,
    pub hits: u32,
    pub misses: u32,
    pub ms: u64,
}

#[derive(Debug, Deserialize)]
pub struct LessonRun {
    pub lesson_id: String,
    /// `es` or `us`.
    pub layout: String,
    pub duration_ms: u64,
    pub wpm: f64,
    pub accuracy: f64,
    pub target_wpm: f64,
    pub keys: Vec<KeyCount>,
    #[serde(default)]
    pub bigrams: Vec<PairCount>,
    /// Characters of the lesson text typed (0.7.2: lessons count as typing).
    #[serde(default)]
    pub chars: u32,
    /// Longest run without a mistake.
    #[serde(default)]
    pub best_run: u32,
    /// Tier of a path lesson (1.2.0): 0 Inicial, 1 Intermedio, 2 Difícil. Other exercises send 0.
    #[serde(default)]
    pub tier: u8,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Saved {
    pub stars: u8,
    /// Best stars before this run (in this tier for a path lesson).
    pub best_before: u8,
    /// XP actually given (repeat XP stops at the daily cap).
    pub xp: u32,
    /// Path lessons: the tier stored (a locked one falls back to the highest open one)…
    pub tier: u8,
    /// …whether its medal was earned for the first time now…
    pub new_medal: bool,
    /// …and the target pace the stars were judged against (frozen per tier).
    pub target_wpm: f64,
}

/// Known lesson keyboard layouts; anything else counts as Spanish (the first one shipped).
fn layout_id(s: &str) -> &'static str {
    match s {
        "us" => "us",
        "fr" => "fr",
        "de" => "de",
        _ => "es",
    }
}

/// Exactly two letters (no spaces, digits or punctuation).
fn is_pair(s: &str) -> bool {
    s.chars().count() == 2 && s.chars().all(char::is_alphabetic)
}

fn clean_id(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).take(48).collect()
}

/// Best stars per tier of one lesson in `layout`.
fn tier_stars(conn: &Connection, layout: &str, id: &str) -> rusqlite::Result<core::TierStars> {
    let mut out = [0; core::TIERS];
    let mut stmt = conn.prepare("SELECT tier, MAX(stars) FROM lesson_results WHERE lesson_id = ?1 AND layout = ?2 GROUP BY tier")?;
    for row in stmt.query_map(params![id, layout], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u8>(1)?)))? {
        let (tier, stars) = row?;
        if let Some(slot) = usize::try_from(tier).ok().and_then(|t| out.get_mut(t)) {
            *slot = stars;
        }
    }
    Ok(out)
}

/// The target a run of a path lesson's tier is judged against: the frozen one if there is one; else
/// the one the page showed at the start (when it is fair: 5 wpm up to the tier's ceiling), or the one
/// computed now. The first run freezes it, so getting faster later never moves the goal, but only once
/// the everyday speed is known (until then it follows the unit base and may still change).
fn run_target(conn: &Connection, layout: &str, lesson: &core::PathLesson, tier: usize, shown: f64) -> rusqlite::Result<f64> {
    let stored: Option<f64> = conn
        .query_row("SELECT wpm FROM lesson_targets WHERE layout = ?1 AND lesson_id = ?2 AND tier = ?3", params![layout, lesson.id, tier as i64], |r| r.get(0))
        .optional()?;
    if let Some(w) = stored {
        return Ok(w);
    }
    let everyday = everyday_wpm(conn)?;
    let w = if core::valid_target(lesson.base, lesson.gradual, tier, shown) { shown.round() } else { core::tier_target(lesson.base, lesson.gradual, everyday, tier) };
    if everyday.is_some() {
        conn.execute("INSERT OR IGNORE INTO lesson_targets(layout, lesson_id, tier, wpm) VALUES (?1, ?2, ?3, ?4)", params![layout, lesson.id, tier as i64, w])?;
    }
    Ok(w)
}

const DAY_MS: i64 = 86_400_000;

/// Everyday average speed over the last 30 days.
fn everyday_wpm(conn: &Connection) -> rusqlite::Result<Option<f64>> {
    let now = now_ms();
    avg_wpm(conn, now - 30 * DAY_MS, now)
}

/// A one-off XP key already paid (on any day: `xp_events` is only unique per day).
fn paid(conn: &Connection, kind: &str) -> rusqlite::Result<bool> {
    Ok(conn.query_row("SELECT 1 FROM xp_events WHERE kind = ?1 LIMIT 1", [kind], |_| Ok(())).optional()?.is_some())
}

/// Stores a finished lesson and gives its XP. Path lessons (1.2.0) pay one-off rewards per lesson, tier
/// and layout (the first medal, the first three stars) and a small repeat XP otherwise; other exercises
/// keep the 0.4 rule (finishing, plus a one-off bonus the first time with 95 %). Repeat XP is capped per day.
pub fn save(conn: &Connection, run: &LessonRun) -> rusqlite::Result<Saved> {
    let id = clean_id(&run.lesson_id);
    let layout = layout_id(&run.layout);
    let accuracy = run.accuracy.clamp(0.0, 1.0);
    let wpm = if run.wpm.is_finite() { run.wpm.clamp(0.0, 300.0) } else { 0.0 };
    let path = core::path_lesson(layout, &id);
    let before = tier_stars(conn, layout, &id)?;
    let tier = if path.is_some() { core::open_tier(&before, usize::from(run.tier)) } else { 0 };
    let target = match &path {
        Some(l) => run_target(conn, layout, l, tier, run.target_wpm)?,
        None => run.target_wpm,
    };
    let stars = core::stars(accuracy, wpm, target);
    let today = db::today_day(conn)?;
    let best_before = if path.is_some() { before[tier] } else { before.into_iter().max().unwrap_or(0) };
    // One-off rewards this run reaches, as `(xp_events kind, amount)`, and the repeat XP.
    let mut one_off: Vec<(String, u32)> = Vec::new();
    let new_medal = path.is_some() && before[tier] == 0;
    let repeat = if path.is_some() {
        // Keys per lesson, tier and layout. The 0.4 key (`lesson:<layout>:<id>`, the first accurate
        // run) stands for an Inicial medal already paid, so old progress is never paid twice.
        let medal_key = format!("lesson:{layout}:{id}:t{tier}");
        let two_key = format!("{medal_key}:2");
        let three_key = format!("{medal_key}:3");
        let pay_medal = new_medal && !paid(conn, &medal_key)? && !(tier == 0 && paid(conn, &format!("lesson:{layout}:{id}"))?);
        let pay_two = stars >= 2 && before[tier] < 2 && !paid(conn, &two_key)?;
        let pay_three = stars == 3 && before[tier] < 3 && !paid(conn, &three_key)?;
        if pay_medal {
            one_off.push((medal_key, core::MEDAL_XP[tier]));
        }
        if pay_two {
            one_off.push((two_key, core::TIER_TWO_STARS_XP));
        }
        if pay_three {
            one_off.push((three_key, core::TIER_THREE_STARS_XP));
        }
        core::tier_xp(tier, pay_medal, pay_two, pay_three).1
    } else {
        let accurate_before: bool = conn
            .query_row("SELECT 1 FROM lesson_results WHERE lesson_id = ?1 AND layout = ?2 AND accuracy >= ?3", params![id, layout, core::TWO_STARS], |_| Ok(()))
            .optional()?
            .is_some();
        if !accurate_before && accuracy >= core::TWO_STARS {
            one_off.push((format!("lesson:{layout}:{id}"), core::FIRST_ACCURATE_XP));
        }
        core::LESSON_XP
    };
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO lesson_results(lesson_id, layout, ts, day, duration_ms, wpm, accuracy, stars, as_burst, tier) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![id, layout, now_ms(), today, run.duration_ms.min(3_600_000) as i64, wpm, accuracy, stars, run.chars > 0, tier as i64],
    )?;
    for k in run.keys.iter().filter(|k| k.key.chars().count() == 1) {
        tx.execute(
            "INSERT INTO key_stats(layout, key, hits, misses, total_ms) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(layout, key) DO UPDATE SET hits = hits + excluded.hits, misses = misses + excluded.misses, total_ms = total_ms + excluded.total_ms",
            params![layout, k.key, k.hits, k.misses, k.ms.min(600_000) as i64],
        )?;
    }
    for b in run.bigrams.iter().take(400).filter(|b| is_pair(&b.pair)) {
        tx.execute(
            "INSERT INTO bigram_stats(layout, pair, hits, misses, total_ms) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(layout, pair) DO UPDATE SET hits = hits + excluded.hits, misses = misses + excluded.misses, total_ms = total_ms + excluded.total_ms",
            params![layout, b.pair.to_lowercase(), b.hits, b.misses, b.ms.min(600_000) as i64],
        )?;
    }
    let mut xp = 0;
    // Daily repeat XP, capped: the amount only grows up to the cap.
    if repeat > 0 {
        let cap = core::LESSON_XP_DAILY_MAX;
        let had: u32 = tx.query_row("SELECT amount FROM xp_events WHERE day = ?1 AND kind = 'lessons'", [today], |r| r.get(0)).optional()?.unwrap_or(0);
        tx.execute(
            "INSERT INTO xp_events(ts, day, kind, amount) VALUES (?1, ?2, 'lessons', ?3)
             ON CONFLICT(day, kind) DO UPDATE SET amount = MIN(?4, amount + excluded.amount)",
            params![now_ms(), today, repeat, cap],
        )?;
        xp += (had + repeat).min(cap).saturating_sub(had);
    }
    for (kind, amount) in &one_off {
        let added = tx.execute("INSERT OR IGNORE INTO xp_events(ts, day, kind, amount) VALUES (?1, ?2, ?3, ?4)", params![now_ms(), today, kind, amount])?;
        xp += amount * added as u32;
    }
    tx.commit()?;
    Ok(Saved { stars, best_before, xp, tier: tier as u8, new_medal, target_wpm: target })
}

#[derive(Debug, Serialize)]
pub struct Progress {
    /// `(lesson id, best stars in any tier, times done, best wpm)`. The best wpm is the sprint's personal best.
    pub lessons: Vec<(String, u8, u32, f64)>,
    /// `(lesson id, best stars per tier)` of the lessons done in this layout (1.2.0).
    pub tiers: Vec<(String, core::TierStars)>,
    /// `(lesson id, tier, target wpm)`: the frozen targets (tiers without one follow the everyday speed).
    pub targets: Vec<(String, u8, f64)>,
    /// Path lessons done before 1.2.0 (an Inicial result older than the migration): under the old rule,
    /// done once was enough to open the next lesson, and it still is for them.
    pub legacy: Vec<String>,
    /// `(lesson id, best stars)` of the lessons done today («Texto del día», «Tu práctica del día»).
    pub today: Vec<(String, u8)>,
    /// Average speed of the last lessons in this layout, for the «Ritmo» pacer and the daily practice size.
    pub recent_wpm: Option<f64>,
    /// Everyday average speed over the last 30 days, to set fair lesson targets.
    pub everyday_wpm: Option<f64>,
    /// Real (everyday) speed in the 14 days before the first lesson and in the last 14 days, once
    /// lessons started at least a week ago: "desde que empezaste las lecciones…".
    pub before_after: Option<(f64, f64)>,
}

/// Duration-weighted average wpm of bursts in `[from, to)` (ms), if there is enough typing.
fn avg_wpm(conn: &Connection, from: i64, to: i64) -> rusqlite::Result<Option<f64>> {
    let (intervals, ms, n): (f64, f64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(MAX(chars - 1, 0)), 0), COALESCE(SUM(end_ms - start_ms), 0), COUNT(*) FROM bursts WHERE start_ms >= ?1 AND start_ms < ?2",
        params![from, to],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok((n >= 10 && ms > 0.0).then(|| intervals / 5.0 / (ms / 60_000.0)))
}

/// Best stars per lesson and tier in `layout`.
fn all_tier_stars(conn: &Connection, layout: &str) -> rusqlite::Result<Vec<(String, core::TierStars)>> {
    let mut stmt = conn.prepare("SELECT lesson_id, tier, MAX(stars) FROM lesson_results WHERE layout = ?1 GROUP BY lesson_id, tier ORDER BY lesson_id")?;
    let mut out: Vec<(String, core::TierStars)> = Vec::new();
    for row in stmt.query_map([layout], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, u8>(2)?)))? {
        let (id, tier, stars) = row?;
        let Some(t) = usize::try_from(tier).ok().filter(|t| *t < core::TIERS) else { continue };
        match out.last_mut() {
            Some(last) if last.0 == id => last.1[t] = stars,
            _ => {
                let mut s = [0; core::TIERS];
                s[t] = stars;
                out.push((id, s));
            }
        }
    }
    Ok(out)
}

fn stored_targets(conn: &Connection, layout: &str) -> rusqlite::Result<Vec<(String, u8, f64)>> {
    let mut stmt = conn.prepare("SELECT lesson_id, tier, wpm FROM lesson_targets WHERE layout = ?1 ORDER BY lesson_id, tier")?;
    let rows = stmt.query_map([layout], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    rows.collect()
}

/// Lessons of `layout` with an Inicial result from before 1.2.0 (none on installs that started later).
fn legacy_done(conn: &Connection, layout: &str) -> rusqlite::Result<Vec<String>> {
    let Some(since) = db::get_raw(conn, "lesson_tiers_since")?.and_then(|v| v.parse::<i64>().ok()) else { return Ok(Vec::new()) };
    let mut stmt = conn.prepare("SELECT DISTINCT lesson_id FROM lesson_results WHERE layout = ?1 AND tier = 0 AND ts < ?2 ORDER BY lesson_id")?;
    let rows = stmt.query_map(params![layout, since], |r| r.get(0))?;
    rows.collect()
}

/// Lesson progress for the page (read only: targets are frozen by `save`).
pub fn progress(conn: &Connection, layout: &str) -> rusqlite::Result<Progress> {
    let layout = layout_id(layout);
    let mut stmt = conn.prepare("SELECT lesson_id, MAX(stars), COUNT(*), MAX(wpm) FROM lesson_results WHERE layout = ?1 GROUP BY lesson_id")?;
    let lessons = stmt.query_map([layout], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let tiers = all_tier_stars(conn, layout)?;
    let mut stmt = conn.prepare("SELECT lesson_id, MAX(stars) FROM lesson_results WHERE layout = ?1 AND day = ?2 GROUP BY lesson_id")?;
    let today = stmt.query_map(params![layout, db::today_day(conn)?], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let recent_wpm = recent_wpm(conn, layout)?;
    let now = now_ms();
    const DAY: i64 = 86_400_000;
    let everyday_wpm = avg_wpm(conn, now - 30 * DAY, now)?;
    let targets = stored_targets(conn, layout)?;
    let legacy = legacy_done(conn, layout)?;
    let first: Option<i64> = conn.query_row("SELECT MIN(ts) FROM lesson_results", [], |r| r.get(0))?;
    let before_after = match first {
        Some(f) if now - f >= 7 * DAY => avg_wpm(conn, f - 14 * DAY, f)?.zip(avg_wpm(conn, now - 14 * DAY, now)?),
        _ => None,
    };
    Ok(Progress { lessons, tiers, targets, legacy, everyday_wpm, before_after, today, recent_wpm })
}

/// What the lesson badges look at: medals of path lessons in every layout, and whether some layout has
/// gold in a whole row unit or in its whole path.
#[derive(Debug, Default, PartialEq)]
pub struct MedalFacts {
    pub medals: [u32; core::TIERS],
    pub gold_home: bool,
    pub gold_top: bool,
    pub gold_bottom: bool,
    pub gold_all: bool,
}

pub fn medal_facts(conn: &Connection) -> rusqlite::Result<MedalFacts> {
    use std::collections::HashSet;
    let mut stmt = conn.prepare("SELECT DISTINCT layout, lesson_id, tier FROM lesson_results")?;
    let rows: Vec<(String, String, i64)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut f = MedalFacts::default();
    let mut gold: HashSet<(&str, &str)> = HashSet::new();
    for (layout, id, tier) in &rows {
        let Some(t) = usize::try_from(*tier).ok().filter(|t| *t < core::TIERS) else { continue };
        if core::path_lesson(layout, id).is_none() {
            continue;
        }
        f.medals[t] += 1;
        if t == 2 {
            gold.insert((layout.as_str(), id.as_str()));
        }
    }
    for layout in ["es", "us", "fr", "de"] {
        let unit_gold = |unit: &str| core::path_units(layout).find(|u| u.id == unit).is_some_and(|u| u.lessons.iter().all(|id| gold.contains(&(layout, *id))));
        f.gold_home |= unit_gold("home");
        f.gold_top |= unit_gold("top");
        f.gold_bottom |= unit_gold("bottom");
        f.gold_all |= core::path_lessons(layout).iter().all(|l| gold.contains(&(layout, l.id)));
    }
    Ok(f)
}

/// How many recent lessons make the «recent lesson speed».
const RECENT_LESSONS: i64 = 10;

/// Average wpm of the last lessons in `layout` (at least 3 of them, else None).
fn recent_wpm(conn: &Connection, layout: &str) -> rusqlite::Result<Option<f64>> {
    let (avg, n): (Option<f64>, i64) = conn.query_row(
        "SELECT AVG(wpm), COUNT(*) FROM (SELECT wpm FROM lesson_results WHERE layout = ?1 AND wpm > 0 ORDER BY ts DESC, id DESC LIMIT ?2)",
        params![layout, RECENT_LESSONS],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(avg.filter(|_| n >= 3))
}

/// Keys of OUR lesson texts with the most misses or slowest times, hardest first.
pub fn hard_keys(conn: &Connection, layout: &str, n: usize) -> rusqlite::Result<Vec<String>> {
    let layout = layout_id(layout);
    let mut stmt = conn.prepare(
        "SELECT key, (misses + 1.0) / (hits + misses + 2.0) AS miss_rate, total_ms * 1.0 / MAX(hits, 1) AS avg_ms
         FROM key_stats WHERE layout = ?1 AND hits + misses >= 5 AND key <> ' '",
    )?;
    let mut rows: Vec<(String, f64, f64)> = stmt.query_map([layout], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    let mean_ms = if rows.is_empty() { 1.0 } else { rows.iter().map(|r| r.2).sum::<f64>() / rows.len() as f64 };
    // Score: misses weigh most, slowness adds a little.
    rows.sort_by(|a, b| (b.1 * 3.0 + b.2 / mean_ms).total_cmp(&(a.1 * 3.0 + a.2 / mean_ms)));
    Ok(rows.into_iter().take(n).map(|r| r.0).collect())
}

/// Letter pairs of OUR lesson texts with the most misses or slowest times, hardest first.
pub fn hard_bigrams(conn: &Connection, layout: &str, n: usize) -> rusqlite::Result<Vec<String>> {
    let layout = layout_id(layout);
    let mut stmt = conn.prepare(
        "SELECT pair, (misses + 1.0) / (hits + misses + 2.0) AS miss_rate, total_ms * 1.0 / MAX(hits, 1) AS avg_ms
         FROM bigram_stats WHERE layout = ?1 AND hits + misses >= 5",
    )?;
    let mut rows: Vec<(String, f64, f64)> = stmt.query_map([layout], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    let mean_ms = if rows.is_empty() { 1.0 } else { rows.iter().map(|r| r.2).sum::<f64>() / rows.len() as f64 };
    rows.sort_by(|a, b| (b.1 * 3.0 + b.2 / mean_ms).total_cmp(&(a.1 * 3.0 + a.2 / mean_ms)));
    Ok(rows.into_iter().take(n).map(|r| r.0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("tapomo-lessons-{}-{n}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        db::open(&path).unwrap()
    }

    fn run(acc: f64, wpm: f64, keys: Vec<KeyCount>) -> LessonRun {
        LessonRun { lesson_id: "home-1".into(), layout: "es".into(), duration_ms: 120_000, wpm, accuracy: acc, target_wpm: 20.0, keys, bigrams: vec![], chars: 0, best_run: 0, tier: 0 }
    }

    /// A run of a path lesson in a tier (no target shown: the app computes it).
    fn tier_run(id: &str, tier: u8, acc: f64, wpm: f64) -> LessonRun {
        LessonRun { lesson_id: id.into(), tier, target_wpm: 0.0, ..run(acc, wpm, vec![]) }
    }

    /// 10 bursts at about 60 wpm in the last hour: the everyday speed is known.
    fn fast_typist(c: &Connection) {
        let app = db::intern_app(c, "a.exe").unwrap();
        let end: i64 = c.query_row("SELECT CAST(strftime('%s', 'now') AS INTEGER) * 1000", [], |r| r.get(0)).unwrap();
        for k in 0..10 {
            let start = (end - 3_600_000 + k * 120_000) as u64;
            db::insert_burst(c, &tapomo_core::Burst { app_id: app, start_ms: start, end_ms: start + 60_000, chars: 301, backspaces: 0, word_deletes: 0, peak_wpm: None, best_streak: 10, mash: false }).unwrap();
        }
    }

    fn short(s: &Saved) -> (u8, u32, u8, bool) {
        (s.stars, s.xp, s.tier, s.new_medal)
    }

    #[test]
    fn exercises_off_the_path_keep_one_rating_and_the_accuracy_bonus_once() {
        let c = mem();
        let lib = |acc, wpm| LessonRun { lesson_id: "es-001".into(), ..run(acc, wpm, vec![]) };
        let a = save(&c, &lib(0.9, 15.0)).unwrap();
        assert_eq!((a.stars, a.best_before, a.xp, a.new_medal), (1, 0, 10, false));
        let b = save(&c, &lib(0.99, 25.0)).unwrap();
        assert_eq!((b.stars, b.best_before, b.xp, b.target_wpm), (3, 1, 20, 20.0));
        let again = save(&c, &LessonRun { tier: 2, ..lib(0.99, 25.0) }).unwrap();
        assert_eq!((again.xp, again.tier), (10, 0), "the accuracy bonus is once per lesson; no tiers off the path");
        let p = progress(&c, "es").unwrap();
        assert_eq!(p.lessons, vec![("es-001".to_string(), 3, 3, 25.0)]);
        assert_eq!(p.tiers, vec![("es-001".to_string(), [3, 0, 0])]);
        assert!(p.before_after.is_none());
    }

    #[test]
    fn tiers_open_with_three_stars_and_pay_once_per_tier() {
        let c = mem();
        // top-1: base 15, no everyday speed yet → targets 11 / 13 / 14 (70 / 85 / 90 % of the base).
        assert_eq!(short(&save(&c, &tier_run("top-1", 0, 0.90, 30.0)).unwrap()), (1, 20, 0, true), "bronze: 20 XP");
        let b = save(&c, &tier_run("top-1", 0, 0.99, 30.0)).unwrap();
        assert_eq!((short(&b), b.best_before, b.target_wpm), ((3, 15, 0, false), 1, 11.0), "first 2 and 3 stars in the tier: +5 +10");
        assert_eq!(short(&save(&c, &tier_run("top-1", 0, 0.99, 30.0)).unwrap()), (3, 5, 0, false), "a repeat: 5");
        assert_eq!(short(&save(&c, &tier_run("top-1", 1, 0.96, 30.0)).unwrap()), (2, 35, 1, true), "silver (30) and its first 2 stars (5)");
        // Difícil is still locked (2 stars in Intermedio): the run counts as Intermedio.
        assert_eq!(short(&save(&c, &tier_run("top-1", 2, 0.99, 30.0)).unwrap()), (3, 10, 1, false));
        let g = save(&c, &tier_run("top-1", 2, 0.99, 30.0)).unwrap();
        assert_eq!((short(&g), g.target_wpm), ((3, 55, 2, true), 14.0), "gold (40), its two (5) and three stars (10) at once");
        let p = progress(&c, "es").unwrap();
        assert_eq!(p.tiers, vec![("top-1".to_string(), [3, 3, 3])]);
        assert_eq!(p.lessons, vec![("top-1".to_string(), 3, 6, 30.0)], "the old summary keeps working (challenges, sprint best)");
        assert!(p.targets.is_empty(), "nothing is frozen while the everyday speed is unknown");
        assert!(p.legacy.is_empty(), "a fresh install has no old progress");
        // Another layout has its own medals and keys.
        assert_eq!(short(&save(&c, &LessonRun { layout: "us".into(), ..tier_run("top-1", 1, 0.9, 30.0) }).unwrap()), (1, 20, 0, true));
    }

    #[test]
    fn repeat_xp_has_a_daily_cap_and_first_passes_do_not() {
        let c = mem();
        let mut total = 0;
        for _ in 0..25 {
            total += save(&c, &tier_run("bottom-1", 0, 0.5, 10.0)).unwrap().xp;
        }
        let row: i64 = c.query_row("SELECT amount FROM xp_events WHERE kind = 'lessons'", [], |r| r.get(0)).unwrap();
        assert_eq!(row, 120, "24 repeats × 5, capped at 120");
        assert_eq!(total, 20 + 120, "the medal plus the capped repeats; capped runs report 0");
        assert_eq!(save(&c, &tier_run("bottom-1", 0, 0.5, 10.0)).unwrap().xp, 0);
        // A first pass on the same day still pays.
        assert_eq!(save(&c, &tier_run("bottom-1", 0, 0.99, 30.0)).unwrap().xp, 15, "first 2 and 3 stars");
    }

    #[test]
    fn old_progress_is_never_paid_twice() {
        let c = mem();
        // Before 1.2.0: home-2 done with 2 stars (the accuracy bonus paid), home-3 with 3 stars but
        // an accuracy bonus paid on another day.
        let old = |id: &str, stars: u8| {
            c.execute("INSERT INTO lesson_results(lesson_id, layout, ts, day, duration_ms, wpm, accuracy, stars) VALUES (?1, 'es', 0, 1, 1000, 20, 0.97, ?2)", params![id, stars])
                .unwrap();
            c.execute("INSERT INTO xp_events(ts, day, kind, amount) VALUES (0, 1, ?1, 10)", [format!("lesson:es:{id}")]).unwrap();
        };
        old("home-2", 2);
        old("home-3", 3);
        assert_eq!(short(&save(&c, &tier_run("home-2", 0, 0.9, 10.0)).unwrap()), (1, 5, 0, false), "no bronze again: a repeat");
        assert_eq!(short(&save(&c, &tier_run("home-2", 0, 0.99, 30.0)).unwrap()).1, 10, "the first 3 stars are new");
        assert_eq!(short(&save(&c, &tier_run("home-3", 0, 0.99, 30.0)).unwrap()), (3, 5, 0, false), "3 stars already: a repeat");
        assert_eq!(short(&save(&c, &tier_run("home-3", 1, 0.99, 30.0)).unwrap()), (3, 45, 1, true), "silver is new (30 + 5 + 10)");
        // A key paid without a result row (a deleted row, say) still stops a second bronze.
        c.execute("INSERT INTO xp_events(ts, day, kind, amount) VALUES (0, 1, 'lesson:es:home-4', 10)", []).unwrap();
        assert_eq!(short(&save(&c, &tier_run("home-4", 0, 0.9, 10.0)).unwrap()), (1, 5, 0, true));
    }

    #[test]
    fn the_first_run_freezes_the_target_it_showed_once_the_pace_is_known() {
        let c = mem();
        let shown = |tier: u8, target: f64| LessonRun { target_wpm: target, ..tier_run("home-1a", tier, 0.9, 30.0) };
        // Unknown everyday speed: the run is judged on what the page showed, but nothing is frozen.
        assert_eq!(save(&c, &shown(0, 8.0)).unwrap().target_wpm, 8.0);
        assert!(progress(&c, "es").unwrap().targets.is_empty());
        fast_typist(&c);
        // An unfair shown target (above home-1a's ceiling, 12 × 0.8 → 10) is replaced by the computed one.
        let s = save(&c, &shown(0, 50.0)).unwrap();
        assert_eq!(s.target_wpm, 10.0, "70 % of 60, capped at 10");
        assert_eq!(progress(&c, "es").unwrap().targets, vec![("home-1a".to_string(), 0, 10.0)], "frozen by that run");
        assert_eq!(save(&c, &shown(0, 9.0)).unwrap().target_wpm, 10.0, "frozen: later runs keep it");
        // A fair shown target is the one judged and frozen.
        save(&c, &LessonRun { target_wpm: 10.0, ..tier_run("home-1a", 0, 0.99, 30.0) }).unwrap(); // 3 stars: Intermedio opens
        assert_eq!(save(&c, &shown(1, 11.0)).unwrap().target_wpm, 11.0);
        let p = progress(&c, "es").unwrap();
        assert_eq!(p.targets, vec![("home-1a".to_string(), 0, 10.0), ("home-1a".to_string(), 1, 11.0)]);
        // Tiers never run have no frozen target.
        assert!(!p.targets.iter().any(|t| t.0 == "home-1b" || t.1 == 2));
    }

    #[test]
    fn the_migration_turns_old_stars_into_inicial_stars_and_keeps_the_old_unlock() {
        let path = std::env::temp_dir().join(format!("tapomo-lessons-mig-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            // A 1.1 database: no tier column, no targets table.
            let c = db::open(&path).unwrap();
            assert!(db::get_raw(&c, "lesson_tiers_since").unwrap().is_none(), "a fresh install has no old rule");
            c.execute_batch("DROP TABLE lesson_targets; ALTER TABLE lesson_results DROP COLUMN tier; PRAGMA user_version = 12;").unwrap();
            // 1 star in the first five lessons, nothing later.
            for id in ["home-1a", "home-1b", "home-1", "home-2a", "home-2"] {
                c.execute("INSERT INTO lesson_results(lesson_id, layout, ts, day, duration_ms, wpm, accuracy, stars) VALUES (?1, 'es', 0, 1, 1000, 20, 0.9, 1)", [id]).unwrap();
            }
            c.execute("INSERT INTO lesson_results(lesson_id, layout, ts, day, duration_ms, wpm, accuracy, stars) VALUES ('home-1a', 'es', 0, 1, 1000, 20, 0.99, 3)", []).unwrap();
        }
        let c = db::open(&path).unwrap();
        assert_eq!(c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), db::SCHEMA_VERSION);
        let p = progress(&c, "es").unwrap();
        let tiers: std::collections::HashMap<_, _> = p.tiers.iter().cloned().collect();
        assert_eq!(tiers["home-1a"], [3, 0, 0], "3 stars before: Intermedio is open");
        assert_eq!(tiers["home-2"], [1, 0, 0]);
        assert_eq!(p.legacy.len(), 5);
        // The page's rule: lesson 6 (home-2w) stays open as before; lesson 7 waits.
        let ids: Vec<_> = tapomo_core::lessons::path_lessons("es").into_iter().map(|l| l.id).collect();
        let stars: Vec<_> = ids.iter().map(|id| tiers.get(*id).copied().unwrap_or([0; 3])).collect();
        let legacy: Vec<bool> = ids.iter().map(|id| p.legacy.iter().any(|l| l == id)).collect();
        let open = tapomo_core::lessons::path_open(&stars, &legacy);
        assert_eq!(&open[..7], &[true, true, true, true, true, true, false]);
        // New results are not legacy.
        save(&c, &tier_run("home-2w", 0, 0.9, 30.0)).unwrap();
        assert_eq!(progress(&c, "es").unwrap().legacy.len(), 5);
    }

    #[test]
    fn medal_facts_count_path_medals_and_whole_gold_units() {
        let c = mem();
        let add = |layout: &str, id: &str, tier: i64| {
            c.execute("INSERT INTO lesson_results(lesson_id, layout, ts, day, duration_ms, wpm, accuracy, stars, tier) VALUES (?1, ?2, 0, 1, 1000, 20, 1, 3, ?3)", params![id, layout, tier])
                .unwrap();
        };
        add("es", "es-001", 0); // a library text: no medal
        add("es", "home-1a", 0);
        add("es", "home-1a", 0);
        add("us", "home-1a", 0);
        let f = medal_facts(&c).unwrap();
        assert_eq!(f, MedalFacts { medals: [2, 0, 0], ..MedalFacts::default() }, "once per lesson, tier and layout");
        for id in tapomo_core::lessons::PATH[0].lessons {
            add("us", id, 1);
            add("us", id, 2);
        }
        let f = medal_facts(&c).unwrap();
        assert_eq!((f.medals, f.gold_home, f.gold_top, f.gold_all), ([2, 8, 8], true, false, false));
        for l in tapomo_core::lessons::path_lessons("us") {
            add("us", l.id, 2);
        }
        let f = medal_facts(&c).unwrap();
        assert!(f.gold_top && f.gold_bottom && f.gold_all);
        assert_eq!(f.medals[2], 35);
    }

    #[test]
    fn progress_has_the_best_speed_today_and_the_recent_pace() {
        let c = mem();
        let at = |id: &str, acc: f64, wpm: f64| LessonRun { lesson_id: id.into(), ..run(acc, wpm, vec![]) };
        save(&c, &at("sprint-1m", 0.9, 31.5)).unwrap();
        assert_eq!(progress(&c, "es").unwrap().recent_wpm, None, "fewer than three lessons give no pace");
        save(&c, &at("sprint-1m", 0.97, 44.0)).unwrap();
        save(&c, &at("es-001", 0.96, 30.0)).unwrap();
        let p = progress(&c, "es").unwrap();
        let sprint = p.lessons.iter().find(|l| l.0 == "sprint-1m").unwrap();
        assert_eq!((sprint.2, sprint.3), (2, 44.0), "personal best = highest wpm");
        let mut today = p.today.clone();
        today.sort();
        assert_eq!(today, vec![("es-001".to_string(), 2), ("sprint-1m".to_string(), 2)]);
        let r = p.recent_wpm.unwrap();
        assert!((r - (31.5 + 44.0 + 30.0) / 3.0).abs() < 1e-9, "{r}");
        // Another layout has its own progress.
        let us = progress(&c, "us").unwrap();
        assert!(us.lessons.is_empty() && us.today.is_empty() && us.recent_wpm.is_none());
        // Results of other days are not «today».
        c.execute("UPDATE lesson_results SET day = day - 1 WHERE lesson_id = 'es-001'", []).unwrap();
        assert_eq!(progress(&c, "es").unwrap().today, vec![("sprint-1m".to_string(), 2)]);
    }

    #[test]
    fn recent_pace_uses_only_the_last_ten() {
        let c = mem();
        for _ in 0..5 {
            save(&c, &run(0.9, 10.0, vec![])).unwrap();
        }
        for _ in 0..10 {
            save(&c, &run(0.9, 40.0, vec![])).unwrap();
        }
        assert_eq!(progress(&c, "es").unwrap().recent_wpm, Some(40.0));
    }

    #[test]
    fn library_and_sprint_ids_are_kept() {
        assert_eq!(clean_id("es-001"), "es-001");
        assert_eq!(clean_id("sprint-1m"), "sprint-1m");
        assert_eq!(clean_id("finger-9"), "finger-9");
    }

    #[test]
    fn a_lesson_stored_as_a_burst_counts_once_and_follows_the_goal_setting() {
        let c = mem();
        // What the tracker stores for a lesson: a burst of the lessons app, plus the result row.
        let end: i64 = c.query_row("SELECT CAST(strftime('%s', 'now') AS INTEGER) * 1000", [], |r| r.get(0)).unwrap();
        let app = db::intern_app(&c, db::LESSONS_APP).unwrap();
        db::insert_burst(&c, &tapomo_core::Burst { app_id: app, start_ms: end as u64 - 120_000, end_ms: end as u64, chars: 300, backspaces: 0, word_deletes: 0, peak_wpm: Some(30.0), best_streak: 80, mash: false }).unwrap();
        save(&c, &LessonRun { chars: 300, best_run: 80, ..run(0.95, 30.0, vec![]) }).unwrap();
        assert_eq!(db::today_active_ms(&c).unwrap(), 120_000, "not twice");
        assert_eq!(db::daily_active(&c).unwrap().iter().map(|d| d.1).sum::<u64>(), 120_000);
        let mut s = db::get_settings(&c).unwrap();
        s.lessons_in_goal = false;
        db::set_settings(&c, &s).unwrap();
        assert_eq!(db::today_active_ms(&c).unwrap(), 0);
        assert_eq!(db::daily_active(&c).unwrap().iter().map(|d| d.1).sum::<u64>(), 0);
    }

    #[test]
    fn lesson_time_joins_the_day_once() {
        let c = mem();
        let start: i64 = c.query_row("SELECT CAST(strftime('%s', 'now') AS INTEGER) * 1000 - 60000", [], |r| r.get(0)).unwrap();
        let app = db::intern_app(&c, "test.exe").unwrap();
        db::insert_burst(&c, &tapomo_core::Burst { app_id: app, start_ms: start as u64, end_ms: start as u64 + 30_000, chars: 100, backspaces: 0, word_deletes: 0, peak_wpm: None, best_streak: 10, mash: false }).unwrap();
        save(&c, &run(0.9, 15.0, vec![])).unwrap(); // 120 s
        let days = db::daily_active(&c).unwrap();
        assert_eq!(days.len(), 1, "{days:?}");
        assert_eq!(days[0].1, 150_000);
        assert_eq!(db::today_active_ms(&c).unwrap(), 150_000);
        let mut s = db::get_settings(&c).unwrap();
        s.lessons_in_goal = false;
        db::set_settings(&c, &s).unwrap();
        assert_eq!(db::today_active_ms(&c).unwrap(), 30_000);
    }

    #[test]
    fn daily_xp_cap() {
        let c = mem();
        for _ in 0..15 {
            save(&c, &LessonRun { lesson_id: "pangrams".into(), ..run(0.5, 10.0, vec![]) }).unwrap();
        }
        let xp: i64 = c.query_row("SELECT amount FROM xp_events WHERE kind = 'lessons'", [], |r| r.get(0)).unwrap();
        assert_eq!(xp, 120);
    }

    #[test]
    fn hard_keys_rank_misses_first() {
        let c = mem();
        let k = |key: &str, hits, misses, ms| KeyCount { key: key.into(), hits, misses, ms };
        save(&c, &run(0.9, 15.0, vec![k("a", 50, 0, 10_000), k("ñ", 10, 8, 9_000), k("j", 30, 1, 9_000), k("x", 2, 2, 1_000), k("ab", 9, 9, 9)])).unwrap();
        let hard = hard_keys(&c, "es", 2).unwrap();
        assert_eq!(hard[0], "ñ");
        assert!(!hard.contains(&"x".to_string()), "too few tries to judge");
        assert!(hard_keys(&c, "us", 3).unwrap().is_empty());
    }

    #[test]
    fn hard_bigrams_rank_misses_first_and_skip_junk() {
        let c = mem();
        let p = |pair: &str, hits, misses, ms| PairCount { pair: pair.into(), hits, misses, ms };
        let mut r = run(0.9, 15.0, vec![]);
        r.bigrams = vec![p("es", 50, 0, 10_000), p("br", 10, 8, 9_000), p("ue", 30, 3, 9_000), p("xy", 2, 2, 1_000), p("a ", 9, 9, 9), p("abc", 9, 9, 9), p("1a", 9, 9, 9)];
        save(&c, &r).unwrap();
        save(&c, &r).unwrap(); // totals add up across lessons
        let hard = hard_bigrams(&c, "es", 2).unwrap();
        assert_eq!(hard, vec!["br".to_string(), "xy".to_string()], "50 % misses beat 9 %, once there are 5 samples");
        let all = hard_bigrams(&c, "es", 10).unwrap();
        assert_eq!(all.len(), 4, "es, br, ue and xy (4 + 4 samples after two lessons)");
        assert!(!all.iter().any(|x| x == "a " || x == "abc" || x == "1a"));
        assert!(hard_bigrams(&c, "us", 3).unwrap().is_empty());
    }
}
