//! Naming and pruning of the local database copies (`backups/` in the app data folder).
//!
//! Pure logic only: no files, no clock. The copies themselves are made in the app (`backup.rs` there).
//! Two kinds of copy exist: the automatic one made before the first run of a new version
//! (`tapomo-<previous version>-<YYYY-MM-DD>.db`) and the safety copy made before a restore
//! (`tapomo-before-restore-<HHMM>-<YYYY-MM-DD>.db`, with the time so a second restore the same day never overwrites the first).

/// How many copies of each kind are kept.
pub const KEEP: usize = 3;

const SAFETY_TAG: &str = "before-restore";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Made before the first run of a new version; `version` is the one that is being left.
    Auto,
    /// Made before a restore replaced the data.
    BeforeRestore,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    /// Version that wrote the data (empty for [`Kind::BeforeRestore`]).
    pub version: String,
    /// `YYYY-MM-DD`.
    pub date: String,
}

/// `YYYY-MM-DD` (UTC) for a Unix timestamp in seconds.
pub fn date_from_unix(secs: i64) -> String {
    // Howard Hinnant's civil-from-days.
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Keeps a version string safe for a file name (it comes from the settings table).
fn clean_version(version: &str) -> String {
    let v: String = version.trim().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+') { c } else { '_' }).collect();
    if v.is_empty() {
        "unknown".into()
    } else {
        v
    }
}

pub fn auto_name(previous_version: &str, date: &str) -> String {
    format!("tapomo-{}-{date}.db", clean_version(previous_version))
}

/// `HHMM` (UTC) for a Unix timestamp in seconds.
pub fn hhmm_from_unix(secs: i64) -> String {
    let m = secs.rem_euclid(86_400) / 60;
    format!("{:02}{:02}", m / 60, m % 60)
}

pub fn safety_name(hhmm: &str, date: &str) -> String {
    format!("tapomo-{SAFETY_TAG}-{hhmm}-{date}.db")
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

/// Reads a file name made by [`auto_name`] / [`safety_name`]; anything else is not ours.
pub fn parse(name: &str) -> Option<Entry> {
    let stem = name.strip_prefix("tapomo-")?.strip_suffix(".db")?;
    if stem.len() < 12 {
        return None;
    }
    let (rest, date) = stem.split_at(stem.len() - 10);
    let version = rest.strip_suffix('-')?;
    if !is_date(date) || version.is_empty() {
        return None;
    }
    let kind = if version.starts_with(SAFETY_TAG) { Kind::BeforeRestore } else { Kind::Auto };
    let version = if kind == Kind::Auto { version.to_string() } else { String::new() };
    Some(Entry { name: name.to_string(), kind, version, date: date.to_string() })
}

/// Our copies among `names`, newest first.
pub fn list(names: &[String]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = names.iter().filter_map(|n| parse(n)).collect();
    entries.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| b.name.cmp(&a.name)));
    entries
}

/// The files to delete so that only the `keep` newest of each kind remain.
pub fn to_delete(names: &[String], keep: usize) -> Vec<String> {
    let entries = list(names);
    let mut out = Vec::new();
    for kind in [Kind::Auto, Kind::BeforeRestore] {
        out.extend(entries.iter().filter(|e| e.kind == kind).skip(keep).map(|e| e.name.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn dates_from_unix_time() {
        assert_eq!(date_from_unix(0), "1970-01-01");
        assert_eq!(date_from_unix(951_782_400), "2000-02-29");
        assert_eq!(date_from_unix(1_795_564_800), "2026-11-25");
        assert_eq!(date_from_unix(1_795_564_799), "2026-11-24");
        assert_eq!(hhmm_from_unix(1_795_564_800 + 14 * 3600 + 32 * 60 + 5), "1432");
    }

    #[test]
    fn names_round_trip() {
        let n = auto_name("1.1.1", "2026-11-25");
        assert_eq!(n, "tapomo-1.1.1-2026-11-25.db");
        let e = parse(&n).unwrap();
        assert_eq!((e.kind, e.version.as_str(), e.date.as_str()), (Kind::Auto, "1.1.1", "2026-11-25"));
        let e = parse(&auto_name("1.2.0-beta.1", "2026-01-02")).unwrap();
        assert_eq!(e.version, "1.2.0-beta.1");
        let e = parse(&safety_name("1432", "2026-11-25")).unwrap();
        assert_eq!((e.kind, e.version.as_str()), (Kind::BeforeRestore, ""));
    }

    #[test]
    fn odd_versions_are_made_safe_and_foreign_files_ignored() {
        assert_eq!(auto_name("../x y", "2026-11-25"), "tapomo-.._x_y-2026-11-25.db");
        assert_eq!(auto_name("", "2026-11-25"), "tapomo-unknown-2026-11-25.db");
        for n in ["tapomo.db", "tapomo.db-wal", "notes.txt", "tapomo-1.0.0-2026-1-5.db", "tapomo--2026-11-25.db", "tapomo-1.0.0-2026-11-25.db.tmp"] {
            assert!(parse(n).is_none(), "{n}");
        }
    }

    #[test]
    fn keeps_the_three_newest_of_each_kind() {
        let files = names(&[
            "tapomo-1.0.0-2026-08-01.db",
            "tapomo-1.0.2-2026-09-01.db",
            "tapomo-1.1.0-2026-10-01.db",
            "tapomo-1.1.1-2026-11-01.db",
            "tapomo-1.2.0-2026-11-25.db",
            "tapomo-before-restore-1200-2026-09-01.db",
            "tapomo-before-restore-1200-2026-10-01.db",
            "tapomo-before-restore-1200-2026-11-01.db",
            "tapomo-before-restore-1200-2026-11-02.db",
            "tapomo.db",
            "readme.txt",
        ]);
        let mut del = to_delete(&files, KEEP);
        del.sort();
        assert_eq!(del, names(&["tapomo-1.0.0-2026-08-01.db", "tapomo-1.0.2-2026-09-01.db", "tapomo-before-restore-1200-2026-09-01.db"]));
        assert!(to_delete(&files[..3], KEEP).is_empty());
    }

    #[test]
    fn list_is_newest_first() {
        let l = list(&names(&["tapomo-1.0.0-2026-08-01.db", "tapomo-1.1.0-2026-10-01.db", "x"]));
        assert_eq!(l.iter().map(|e| e.version.as_str()).collect::<Vec<_>>(), ["1.1.0", "1.0.0"]);
    }
}
