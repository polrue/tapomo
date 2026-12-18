//! Typing lessons (0.4): stars and XP. The lesson text is ours, so here (and only here) knowing which
//! key was missed is fine; the page sends the counts, never anything typed elsewhere.

/// Accuracy (0–1) for two stars, and for three (with the target pace).
pub const TWO_STARS: f64 = 0.95;
pub const THREE_STARS: f64 = 0.98;

/// Stars for a finished lesson: 1 for finishing, 2 with 95 % accuracy, 3 with 98 % and the target pace.
/// A lesson is never failed: the worst result is one star and "repeat for more".
pub fn stars(accuracy: f64, wpm: f64, target_wpm: f64) -> u8 {
    if accuracy >= THREE_STARS && wpm >= target_wpm {
        3
    } else if accuracy >= TWO_STARS {
        2
    } else {
        1
    }
}

/// XP for a lesson: 10 for finishing it, plus 10 the first time it is done with 95 % accuracy.
pub const LESSON_XP: u32 = 10;
pub const FIRST_ACCURATE_XP: u32 = 10;
/// Lessons give XP at most this many times a day (repeating one lesson 50 times is not a habit).
pub const LESSON_XP_DAILY_CAP: u32 = 10;

pub fn lesson_xp(first_accurate: bool) -> u32 {
    LESSON_XP + if first_accurate { FIRST_ACCURATE_XP } else { 0 }
}

/// Target pace of a lesson: the unit's base, but never above 80 % of the user's own everyday average
/// (people who type slowly still get their three stars), and at least 5 wpm.
pub fn target_wpm(unit_base: f64, everyday_avg: Option<f64>) -> f64 {
    let cap = everyday_avg.filter(|a| *a > 0.0).map_or(unit_base, |a| a * 0.8);
    unit_base.min(cap).max(5.0).round()
}

// ------------------------------------------------------------------ tiers (1.2.0)
// Every lesson of the path (ui/lessons.js, UNITS) has three tiers: 0 Inicial (bronze), 1 Intermedio
// (silver) and 2 Difícil (gold). Finishing a tier earns its medal; stars per tier keep the rules above.
// Library texts, pangrams, sprint, finger trainer and daily practice keep a single star rating.

pub const TIERS: usize = 3;

/// One unit of the path: its target base (wpm), its lesson ids in order and, if not every layout has
/// it, the layouts that do. Mirrors `UNITS` in ui/lessons.js (ui/tests/lessons.test.mjs checks it).
pub struct PathUnit {
    pub id: &'static str,
    pub base: f64,
    pub lessons: &'static [&'static str],
    pub only: Option<&'static [&'static str]>,
}

pub const PATH: &[PathUnit] = &[
    PathUnit { id: "home", base: 12.0, lessons: &["home-1a", "home-1b", "home-1", "home-2a", "home-2", "home-2w", "home-3", "home-4"], only: None },
    PathUnit { id: "top", base: 15.0, lessons: &["top-1", "top-1w", "top-2", "top-2w", "top-3", "top-3w", "top-4"], only: None },
    PathUnit { id: "bottom", base: 18.0, lessons: &["bottom-1", "bottom-1w", "bottom-2", "bottom-2w", "bottom-3", "bottom-3w", "bottom-4"], only: None },
    PathUnit { id: "caps", base: 18.0, lessons: &["caps-1", "caps-2", "caps-3"], only: None },
    PathUnit { id: "numbers", base: 15.0, lessons: &["numbers-1", "numbers-2", "numbers-3"], only: None },
    PathUnit { id: "punct", base: 16.0, lessons: &["punct-1", "punct-2"], only: None },
    PathUnit { id: "accents", base: 16.0, lessons: &["accents-1", "accents-2"], only: Some(&["es", "fr", "de"]) },
    PathUnit { id: "common", base: 22.0, lessons: &["common-1", "common-2"], only: None },
    PathUnit { id: "sentences", base: 22.0, lessons: &["sentences-1", "sentences-2", "sentences-3"], only: None },
];

/// The gradual first lessons (two, three, four letters) ask for less speed.
pub const GRADUAL: &[&str] = &["home-1a", "home-1b", "home-1"];

/// A lesson of the path for one layout.
#[derive(Debug, Clone, PartialEq)]
pub struct PathLesson {
    pub id: &'static str,
    pub unit: &'static str,
    pub base: f64,
    pub gradual: bool,
}

pub fn path_units(layout: &str) -> impl Iterator<Item = &'static PathUnit> + '_ {
    PATH.iter().filter(move |u| u.only.is_none_or(|o| o.contains(&layout)))
}

/// Every lesson of the path for `layout`, in order.
pub fn path_lessons(layout: &str) -> Vec<PathLesson> {
    path_units(layout)
        .flat_map(|u| u.lessons.iter().map(move |id| PathLesson { id, unit: u.id, base: u.base, gradual: GRADUAL.contains(id) }))
        .collect()
}

pub fn path_lesson(layout: &str, id: &str) -> Option<PathLesson> {
    path_lessons(layout).into_iter().find(|l| l.id == id)
}

/// Best stars per tier of one lesson: `[Inicial, Intermedio, Difícil]`, 0 = not finished.
pub type TierStars = [u8; TIERS];

/// Tier 0 is always open; tier n opens with three stars in tier n-1.
pub fn tier_open(s: &TierStars, tier: usize) -> bool {
    tier == 0 || (tier < TIERS && s[tier - 1] >= 3)
}

/// Highest open tier not above `tier` (a page asking for a locked tier gets the one below).
pub fn open_tier(s: &TierStars, tier: usize) -> usize {
    (0..=tier.min(TIERS - 1)).rev().find(|t| tier_open(s, *t)).unwrap_or(0)
}

/// Which lessons of the path are open: the first always; the next with bronze and two stars in the
/// previous one, or when the previous one was done before 1.2.0 (`legacy`: the old rule, "done once",
/// still opens the next one). A lesson done (any tier) stays open, and so does every lesson before it,
/// so progress made under older rules (or before lessons were inserted) never locks.
pub fn path_open(stars: &[TierStars], legacy: &[bool]) -> Vec<bool> {
    let done = |s: &TierStars| s.iter().any(|x| *x > 0);
    let mut later = vec![false; stars.len() + 1];
    for i in (0..stars.len()).rev() {
        later[i] = later[i + 1] || done(&stars[i]);
    }
    (0..stars.len()).map(|i| i == 0 || stars[i - 1][0] >= 2 || legacy.get(i - 1).copied().unwrap_or(false) || later[i]).collect()
}

/// Share of the everyday speed each tier asks for, and its ceiling as a multiple of the unit base.
pub const TIER_SHARE: [f64; TIERS] = [0.70, 0.85, 0.90];
pub const TIER_CEILING: [f64; TIERS] = [1.0, 1.6, 1.9]; // same as ui/lesson-logic.js (2026-12-18, was 1.3 / 1.6)
/// The gradual lessons' ceilings are this share of the normal ones.
pub const GRADUAL_CEILING: f64 = 0.8;

/// Highest target a tier may ask for: the unit base × 1 / 1.6 / 1.9 (× 0.8 for the gradual lessons).
pub fn tier_ceiling(base: f64, gradual: bool, tier: usize) -> f64 {
    base * TIER_CEILING[tier.min(TIERS - 1)] * if gradual { GRADUAL_CEILING } else { 1.0 }
}

/// Target pace of a tier: 70 / 85 / 90 % of the everyday speed (the unit base while it is unknown),
/// capped by the lesson's ceiling for that tier, at least 5 wpm. Frozen by the first run of the tier
/// once the everyday speed is known.
pub fn tier_target(base: f64, gradual: bool, everyday: Option<f64>, tier: usize) -> f64 {
    let ev = everyday.filter(|a| a.is_finite() && *a > 0.0).unwrap_or(base);
    (ev * TIER_SHARE[tier.min(TIERS - 1)]).min(tier_ceiling(base, gradual, tier)).max(5.0).round()
}

/// A target the page showed for a tier is fair if it is between 5 wpm and the tier's ceiling (rounded,
/// as targets are).
pub fn valid_target(base: f64, gradual: bool, tier: usize, wpm: f64) -> bool {
    wpm.is_finite() && wpm >= 5.0 && wpm <= tier_ceiling(base, gradual, tier).round().max(5.0)
}

/// One-off XP the first time a tier's medal is earned (bronze, silver, gold)…
pub const MEDAL_XP: [u32; TIERS] = [20, 30, 40];
/// …the first time a tier reaches two stars (2026-12-18: every improvement pays something)…
pub const TIER_TWO_STARS_XP: u32 = 5;
/// …and the first time a tier reaches three stars.
pub const TIER_THREE_STARS_XP: u32 = 10;
/// A path lesson that earns nothing new: this much per tier (harder tiers pay a bit more), under the daily cap.
pub const TIER_REPEAT_XP: [u32; TIERS] = [5, 6, 8];
/// Daily cap on repeat XP (the 'lessons' row): finishing a lesson repeatedly is not a habit. 120 since 2026-12-18.
pub const LESSON_XP_DAILY_MAX: u32 = 120;

/// XP a path lesson run earns before the daily cap: the one-off rewards it reached, else a repeat.
/// Returns `(one_off, repeat)`; only `repeat` counts against [`LESSON_XP_DAILY_MAX`].
pub fn tier_xp(tier: usize, first_medal: bool, first_two: bool, first_three: bool) -> (u32, u32) {
    let tier = tier.min(TIERS - 1);
    let one_off = if first_medal { MEDAL_XP[tier] } else { 0 }
        + if first_two { TIER_TWO_STARS_XP } else { 0 }
        + if first_three { TIER_THREE_STARS_XP } else { 0 };
    if one_off > 0 {
        (one_off, 0)
    } else {
        (0, TIER_REPEAT_XP[tier])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn star_rules() {
        assert_eq!(stars(0.50, 80.0, 20.0), 1);
        assert_eq!(stars(0.95, 10.0, 20.0), 2);
        assert_eq!(stars(0.979, 30.0, 20.0), 2);
        assert_eq!(stars(0.98, 19.0, 20.0), 2);
        assert_eq!(stars(0.98, 20.0, 20.0), 3);
        assert_eq!(stars(1.0, 50.0, 20.0), 3);
    }

    #[test]
    fn xp() {
        assert_eq!(lesson_xp(false), 10);
        assert_eq!(lesson_xp(true), 20);
    }

    #[test]
    fn tier_targets() {
        // 70 / 85 / 90 % of the everyday speed, under each ceiling (base, ×1.3, ×1.6).
        assert_eq!(tier_target(15.0, false, Some(20.0), 0), 14.0);
        assert_eq!(tier_target(15.0, false, Some(20.0), 1), 17.0);
        assert_eq!(tier_target(15.0, false, Some(20.0), 2), 18.0);
        assert_eq!(tier_target(15.0, false, Some(60.0), 0), 15.0, "ceiling = base");
        assert_eq!(tier_target(15.0, false, Some(60.0), 1), 24.0, "ceiling = base × 1.6");
        assert_eq!(tier_target(15.0, false, Some(60.0), 2), 29.0, "ceiling = base × 1.9 (28.5)");
        // Gradual home lessons: 0.8 × those ceilings.
        assert_eq!(tier_target(12.0, true, Some(60.0), 0), 10.0);
        assert_eq!(tier_target(12.0, true, Some(60.0), 2), 18.0);
        // Unknown everyday speed: the unit base stands in for it.
        assert_eq!(tier_target(20.0, false, None, 0), 14.0);
        assert_eq!(tier_target(20.0, false, Some(0.0), 1), 17.0);
        // Never below 5.
        assert_eq!(tier_target(12.0, false, Some(3.0), 2), 5.0);
    }

    #[test]
    fn tiers_open_with_three_stars() {
        assert!(tier_open(&[0, 0, 0], 0));
        assert!(!tier_open(&[2, 0, 0], 1));
        assert!(tier_open(&[3, 0, 0], 1));
        assert!(!tier_open(&[3, 2, 0], 2));
        assert!(tier_open(&[3, 3, 0], 2));
        assert!(!tier_open(&[3, 3, 3], 3));
        assert_eq!(open_tier(&[3, 1, 0], 2), 1);
        assert_eq!(open_tier(&[0, 0, 0], 2), 0);
        assert_eq!(open_tier(&[3, 3, 0], 9), 2);
    }

    #[test]
    fn next_lesson_needs_bronze_with_two_stars_and_old_progress_never_locks() {
        let none = [false; 5];
        assert_eq!(path_open(&[[0; 3], [0; 3], [0; 3]], &none), [true, false, false]);
        assert_eq!(path_open(&[[1, 0, 0], [0; 3], [0; 3]], &none), [true, false, false], "one star is not enough");
        assert_eq!(path_open(&[[2, 0, 0], [0; 3], [0; 3]], &none), [true, true, false]);
        // Lesson 2 done once with 1 star, then lesson 3: everything up to 3 stays open, and the lesson
        // after 3 opens by the normal rule (3 has 2 stars).
        assert_eq!(path_open(&[[1, 0, 0], [1, 0, 0], [2, 0, 0], [0; 3], [0; 3]], &none), [true, true, true, true, false]);
        // A lesson done with 1 star under the new rule and nothing later: it stays open, the next one waits…
        assert_eq!(path_open(&[[2, 0, 0], [1, 0, 0], [0; 3]], &none), [true, true, false]);
        // …but done with 1 star before 1.2.0, the old rule ("done once") keeps the next one open.
        assert_eq!(path_open(&[[2, 0, 0], [1, 0, 0], [0; 3]], &[false, true, false]), [true, true, true]);
        assert_eq!(path_open(&[[1, 0, 0]; 5], &[true; 5]), [true; 5], "1 star in lessons 1..5 before 1.2.0: lesson 6 still open");
    }

    #[test]
    fn shown_targets_are_checked_against_the_ceiling() {
        assert!(valid_target(15.0, false, 0, 15.0));
        assert!(!valid_target(15.0, false, 0, 16.0));
        assert!(valid_target(15.0, false, 1, 20.0), "19.5 rounds to 20");
        assert!(!valid_target(12.0, true, 0, 11.0), "gradual: 9.6 → 10");
        assert!(!valid_target(15.0, false, 2, 4.0));
        assert!(!valid_target(15.0, false, 2, f64::NAN));
    }

    #[test]
    fn tier_xp_first_pass_and_repeats() {
        assert_eq!(tier_xp(0, true, false, false), (20, 0));
        assert_eq!(tier_xp(1, true, true, true), (45, 0));
        assert_eq!(tier_xp(2, true, false, false), (40, 0));
        assert_eq!(tier_xp(2, false, false, true), (10, 0));
        assert_eq!(tier_xp(1, false, true, false), (5, 0), "first two stars");
        assert_eq!([0, 1, 2].map(|t| tier_xp(t, false, false, false)), [(0, 5), (0, 6), (0, 8)], "repeats");
        assert_eq!(LESSON_XP_DAILY_MAX, 120);
    }

    #[test]
    fn path_catalogue() {
        let es = path_lessons("es");
        let us = path_lessons("us");
        assert_eq!(es.len(), 37);
        assert_eq!(us.len(), 35, "no accents unit on the US layout");
        assert_eq!(es[0], PathLesson { id: "home-1a", unit: "home", base: 12.0, gradual: true });
        assert!(!path_lesson("es", "home-2a").unwrap().gradual);
        assert!(path_lesson("us", "accents-1").is_none());
        assert!(path_lesson("es", "es-001").is_none());
        let ids: std::collections::HashSet<_> = es.iter().map(|l| l.id).collect();
        assert_eq!(ids.len(), es.len());
    }

    #[test]
    fn targets_respect_slow_typists() {
        assert_eq!(target_wpm(25.0, None), 25.0);
        assert_eq!(target_wpm(25.0, Some(60.0)), 25.0);
        assert_eq!(target_wpm(25.0, Some(20.0)), 16.0);
        assert_eq!(target_wpm(25.0, Some(3.0)), 5.0);
    }
}
