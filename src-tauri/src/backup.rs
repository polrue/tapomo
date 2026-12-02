//! Local copies of the database: an automatic one before the first run of a new version, and the
//! manual «Guardar copia…» / «Recuperar copia…» of the settings page. Nothing leaves the PC.
//!
//! Every copy is made with SQLCipher's export (the same route as `keystore::prepare`), which reads
//! through a normal connection, so it is consistent with the WAL. A copy is always written with the
//! encryption the data has *right now* (the current key, or none): a restore therefore never has to
//! care whether the copy came from an encrypted or a plain database.
//!
//! Restoring never touches the open database. The chosen copy is converted into `tapomo.db.restore`
//! and Tapomo restarts; [`apply_pending_restore`] swaps it in at the next start, before anything opens
//! the database, so neither the hook thread nor the UI can race with it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use tapomo_core::backup as names;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::commands::{AppState, CmdResult};
use crate::tracker::Msg;
use crate::{db, keystore, pet};

/// Tables every Tapomo database has since its first version.
const CORE_TABLES: [&str; 4] = ["apps", "bursts", "settings", "exclusions"];

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn dir(db_path: &Path) -> PathBuf {
    db_path.with_file_name("backups")
}

fn pending_restore(db_path: &Path) -> PathBuf {
    db_path.with_extension("db.restore")
}

fn open_with(path: &Path, key: Option<&[u8]>, flags: OpenFlags) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(path, flags)?;
    if let Some(key) = key {
        keystore::unlock(&conn, key)?;
    }
    // Fails with "not a database" when the file is not SQLite or the key does not fit.
    conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))?;
    Ok(conn)
}

/// Opens a copy read-only: plain first, then with the current key (copies of an encrypted database
/// are encrypted with that key).
fn open_copy(path: &Path, key: Option<&[u8]>, read_only: bool) -> rusqlite::Result<Connection> {
    // ATTACH inherits these flags, so the writable one must be able to create the new file.
    let access = if read_only { OpenFlags::SQLITE_OPEN_READ_ONLY } else { OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE };
    let flags = access | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    match open_with(path, None, flags) {
        Ok(c) => Ok(c),
        Err(e) => match key {
            Some(k) => open_with(path, Some(k), flags).map_err(|_| e),
            None => Err(e),
        },
    }
}

/// Error codes returned to the page (it shows `backup.err.<code>`).
const ERR_UNREADABLE: &str = "unreadable";
const ERR_NOT_TAPOMO: &str = "not_tapomo";
const ERR_NEWER: &str = "newer";
const ERR_PENDING: &str = "pending";
const ERR_FAILED: &str = "failed";

/// Whether `conn` holds a Tapomo database this version can migrate; returns its schema version.
fn validate(conn: &Connection) -> Result<i64, &'static str> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|_| ERR_UNREADABLE)?;
    for table in CORE_TABLES {
        let found = conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)", [table], |r| r.get::<_, bool>(0));
        if !found.map_err(|_| ERR_UNREADABLE)? {
            return Err(ERR_NOT_TAPOMO);
        }
    }
    if version < 1 {
        return Err(ERR_NOT_TAPOMO);
    }
    if version > db::SCHEMA_VERSION {
        return Err(ERR_NEWER);
    }
    Ok(version)
}

/// Writes a consistent copy of `src` to `dest`, encrypted with `key` (plain when `None`). The copy is
/// built under a temporary name and checked before it takes its final one.
fn export(src: &Connection, dest: &Path, key: Option<&[u8]>) -> Result<(), String> {
    let part = dest.with_extension("db.part");
    let _ = fs::remove_file(&part);
    let result = (|| -> rusqlite::Result<()> {
        // sqlcipher_export copies tables and data but not the schema version, which migrate() relies on.
        let version: i64 = src.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let key_sql = key.map_or_else(|| "''".to_string(), keystore::key_literal);
        src.execute(&format!("ATTACH DATABASE ?1 AS bk KEY {key_sql}"), [part.to_string_lossy()])?;
        let exported = src.query_row("SELECT sqlcipher_export('bk')", [], |_| Ok(())).and_then(|()| src.execute_batch(&format!("PRAGMA bk.user_version = {version};")));
        src.execute_batch("DETACH DATABASE bk;")?;
        exported?;
        let check = open_with(&part, key, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if validate(&check) != Ok(version) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(())
    })();
    match result {
        Ok(()) => fs::rename(&part, dest).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = fs::remove_file(&part);
            Err(e.to_string())
        }
    }
}

/// Deletes the copies beyond the newest ones of each kind.
fn prune(backups: &Path) {
    let Ok(read) = fs::read_dir(backups) else { return };
    let files: Vec<String> = read.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    for name in names::to_delete(&files, names::KEEP) {
        if let Err(e) = fs::remove_file(backups.join(&name)) {
            log::warn!("could not delete the old copy {name}: {e}");
        }
    }
}

/// Startup, before `db::open` (which migrates): the first run of a new version keeps a copy of the data
/// as the previous version left it. A failure is logged and never stops Tapomo from starting.
pub fn before_update(db_path: &Path, running: &str) {
    match try_before_update(db_path, running) {
        Ok(Some(copy)) => log::info!("copy before updating: {}", copy.display()),
        Ok(None) => {}
        Err(e) => log::error!("could not make the copy before updating: {e}"),
    }
}

fn try_before_update(db_path: &Path, running: &str) -> Result<Option<PathBuf>, String> {
    if !db_path.exists() {
        return Ok(None);
    }
    let key = keystore::load(db_path).map_err(|e| e.to_string())?;
    let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
    if let Some(key) = &key {
        keystore::unlock(&conn, key).map_err(|e| e.to_string())?;
    }
    conn.busy_timeout(Duration::from_secs(3)).map_err(|e| e.to_string())?;
    // A database that is not even at version 1 has no data to protect (and no settings table yet).
    if validate(&conn).is_err() {
        return Ok(None);
    }
    let stored = db::get_raw(&conn, "last_seen_version").ok().flatten();
    let has_data = conn.query_row("SELECT EXISTS(SELECT 1 FROM bursts)", [], |r| r.get::<_, bool>(0)).unwrap_or(false)
        || conn.query_row("SELECT EXISTS(SELECT 1 FROM xp_events)", [], |r| r.get::<_, bool>(0)).unwrap_or(false);
    if !has_data || !pet::is_update(stored.as_deref(), running, has_data) {
        return Ok(None);
    }
    // Up to 1.0.2 the version was not stored: those copies are simply «older».
    let previous = stored.as_deref().map(str::trim).filter(|v| !v.is_empty()).unwrap_or("older");
    let backups = dir(db_path);
    fs::create_dir_all(&backups).map_err(|e| e.to_string())?;
    let copy = backups.join(names::auto_name(previous, &names::date_from_unix(now_secs())));
    export(&conn, &copy, key.as_deref())?;
    prune(&backups);
    Ok(Some(copy))
}

/// Startup, before anything opens the database: swaps in the copy a restore left in
/// `tapomo.db.restore`. Returns true if it did. A restore is not an update, so the restored data is
/// marked as last run by `running` (otherwise the pet and «Novedades» would announce a new version).
pub fn apply_pending_restore(db_path: &Path, running: &str) -> bool {
    let restore = pending_restore(db_path);
    if !restore.exists() {
        return false;
    }
    // Move the old database aside first: if anything below fails it goes back untouched (with its journal
    // still there) and the pending copy waits for the next start.
    let old = db_path.with_extension("db.old");
    let had_db = db_path.exists();
    if had_db {
        if let Err(e) = fs::rename(db_path, &old) {
            log::error!("could not move the current database aside, restore postponed: {e}");
            return false;
        }
    }
    let put_back = || {
        if had_db {
            if let Err(e) = fs::rename(&old, db_path) {
                log::error!("could not put the current database back: {e}");
            }
        }
    };
    // The old database's journal must never be replayed onto the restored file. The shared-memory file
    // goes first: SQLite rebuilds it, so a failure on the WAL still puts back a complete old database.
    for ext in ["db-shm", "db-wal"] {
        let journal = db_path.with_extension(ext);
        if fs::remove_file(&journal).is_err() && journal.exists() {
            log::error!("could not remove {}, restore postponed", journal.display());
            put_back();
            return false;
        }
    }
    match fs::rename(&restore, db_path) {
        Ok(()) => {
            log::info!("database restored from a copy");
            let _ = fs::remove_file(&old); // the safety copy taken before the restore keeps its data
            if let Err(e) = mark_seen(db_path, running) {
                log::warn!("could not mark the restored data as seen: {e}");
            }
            true
        }
        Err(e) => {
            log::error!("could not apply the restored copy: {e}");
            put_back();
            false
        }
    }
}

fn mark_seen(db_path: &Path, running: &str) -> Result<(), String> {
    let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
    if let Some(key) = keystore::load(db_path).map_err(|e| e.to_string())? {
        keystore::unlock(&conn, &key).map_err(|e| e.to_string())?;
    }
    conn.busy_timeout(Duration::from_secs(3)).map_err(|e| e.to_string())?;
    db::set_raw(&conn, "last_seen_version", running).map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct BackupInfo {
    pub name: String,
    pub path: String,
    /// `auto` (before an update) or `safety` (before a restore).
    pub kind: &'static str,
    pub version: String,
    pub date: String,
}

#[derive(Serialize)]
pub struct BackupFile {
    pub path: String,
    pub name: String,
    /// Tapomo version that last ran on the data, when the copy knows it.
    pub app_version: Option<String>,
}

fn data_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

fn list(db_path: &Path) -> Vec<BackupInfo> {
    let backups = dir(db_path);
    let Ok(read) = fs::read_dir(&backups) else { return Vec::new() };
    let files: Vec<String> = read.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    names::list(&files)
        .into_iter()
        .map(|e| BackupInfo {
            path: backups.join(&e.name).to_string_lossy().into_owned(),
            kind: if e.kind == names::Kind::Auto { "auto" } else { "safety" },
            name: e.name,
            version: e.version,
            date: e.date,
        })
        .collect()
}

/// Checks a copy and says what it is; the error is a code for the page.
fn inspect(db_path: &Path, source: &Path) -> Result<BackupFile, &'static str> {
    let key = keystore::load(db_path).map_err(|_| ERR_UNREADABLE)?;
    let conn = open_copy(source, key.as_deref(), true).map_err(|_| ERR_UNREADABLE)?;
    validate(&conn)?;
    Ok(BackupFile {
        path: source.to_string_lossy().into_owned(),
        name: source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        app_version: db::get_raw(&conn, "last_seen_version").ok().flatten(),
    })
}

/// Saves what the live data is now, then prepares `source` to replace it at the next start.
fn prepare_restore(live: &Connection, db_path: &Path, source: &Path) -> Result<(), &'static str> {
    if keystore::has_pending(db_path) {
        return Err(ERR_PENDING);
    }
    if fs::canonicalize(source).ok() == fs::canonicalize(db_path).ok() {
        return Err(ERR_NOT_TAPOMO);
    }
    let key = keystore::load(db_path).map_err(|_| ERR_UNREADABLE)?;
    // Exporting needs a writable connection (to attach the new file), so it works on a private
    // copy: the file the user chose is never opened for writing.
    let work = db_path.with_extension("db.src");
    fs::copy(source, &work).map_err(|_| ERR_UNREADABLE)?;
    let result = prepare_from(live, db_path, &work, key.as_deref());
    for ext in ["db.src", "db.src-journal", "db.src-wal", "db.src-shm"] {
        let _ = fs::remove_file(db_path.with_extension(ext));
    }
    result
}

fn prepare_from(live: &Connection, db_path: &Path, work: &Path, key: Option<&[u8]>) -> Result<(), &'static str> {
    let src = open_copy(work, key, false).map_err(|_| ERR_UNREADABLE)?;
    validate(&src)?;
    let backups = dir(db_path);
    fs::create_dir_all(&backups).map_err(|_| ERR_FAILED)?;
    let now = now_secs();
    let safety = backups.join(names::safety_name(&names::hhmm_from_unix(now), &names::date_from_unix(now)));
    export(live, &safety, key).map_err(|e| {
        log::error!("could not save the current data before restoring: {e}");
        ERR_FAILED
    })?;
    prune(&backups);
    // Written with the *current* encryption, whatever the copy had.
    let restore = pending_restore(db_path);
    let _ = fs::remove_file(&restore);
    export(&src, &restore, key).map_err(|e| {
        log::error!("could not prepare the restore: {e}");
        let _ = fs::remove_file(&restore);
        ERR_FAILED
    })
}

#[tauri::command]
pub fn list_backups(app: AppHandle) -> CmdResult<Vec<BackupInfo>> {
    Ok(list(&data_dir(&app)?.join("tapomo.db")))
}

/// «Guardar copia…»: asks where, then writes a copy of the live data. `None` if the user cancels.
#[tauri::command]
pub async fn save_backup(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Option<String>> {
    let db_path = data_dir(&app)?.join("tapomo.db");
    let default = format!("tapomo-{}.db", names::date_from_unix(now_secs()));
    let Some(chosen) = app.dialog().file().add_filter("Tapomo", &["db"]).set_file_name(default).blocking_save_file() else {
        return Ok(None);
    };
    let dest = chosen.into_path().map_err(|e| e.to_string())?;
    if fs::canonicalize(&dest).ok() == fs::canonicalize(&db_path).ok() {
        return Err(ERR_NOT_TAPOMO.into());
    }
    let key = keystore::load(&db_path).map_err(|e| e.to_string())?;
    let conn = state.db.lock().map_err(|_| "database lock poisoned".to_string())?;
    export(&conn, &dest, key.as_deref()).map_err(|e| {
        log::error!("could not save the copy: {e}");
        ERR_FAILED.to_string()
    })?;
    Ok(Some(dest.to_string_lossy().into_owned()))
}

/// «Recuperar copia…», step 1: asks for a file and checks it. `None` if the user cancels.
#[tauri::command]
pub async fn pick_backup(app: AppHandle) -> CmdResult<Option<BackupFile>> {
    let db_path = data_dir(&app)?.join("tapomo.db");
    let Some(chosen) = app.dialog().file().add_filter("Tapomo", &["db"]).blocking_pick_file() else {
        return Ok(None);
    };
    let path = chosen.into_path().map_err(|e| e.to_string())?;
    inspect(&db_path, &path).map(Some).map_err(str::to_string)
}

/// Step 2 (after the page's confirmation): keeps a copy of the current data, prepares the restore and
/// restarts Tapomo, which swaps the data in before opening anything.
#[tauri::command]
pub fn restore_backup(app: AppHandle, state: State<AppState>, path: String) -> CmdResult<()> {
    let db_path = data_dir(&app)?.join("tapomo.db");
    {
        let conn = state.db.lock().map_err(|_| "database lock poisoned".to_string())?;
        prepare_restore(&conn, &db_path, Path::new(&path)).map_err(str::to_string)?;
    }
    let (ack_tx, ack_rx) = mpsc::sync_channel(1);
    if state.tx.send(Msg::Shutdown(ack_tx)).is_ok() {
        let _ = ack_rx.recv_timeout(Duration::from_secs(2));
    }
    log::info!("restore ready; restarting");
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tapomo-bk-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn with_data(db_path: &Path, marker: &str, last_seen: Option<&str>) {
        let conn = db::open(db_path).unwrap();
        db::set_raw(&conn, "marker", marker).unwrap();
        if let Some(v) = last_seen {
            db::set_raw(&conn, "last_seen_version", v).unwrap();
        }
        conn.execute("INSERT INTO apps(exe) VALUES ('a.exe')", []).unwrap();
        conn.execute("INSERT INTO bursts(app_id, start_ms, end_ms, chars, backspaces, word_deletes, best_streak) VALUES (1, 1, 2, 30, 0, 0, 5)", []).unwrap();
    }

    fn marker(db_path: &Path) -> Option<String> {
        db::get_raw(&db::open(db_path).unwrap(), "marker").unwrap()
    }

    #[test]
    fn copy_before_the_first_run_of_a_new_version() {
        let dir = temp("auto");
        let db_path = dir.join("tapomo.db");
        with_data(&db_path, "v1", Some("1.1.1"));
        assert!(db::open(&db_path).is_ok());
        // Same version: nothing to do.
        try_before_update(&db_path, "1.1.1").unwrap();
        assert!(list(&db_path).is_empty());
        // New version: one copy named after the old one, openable and with the old data.
        let copy = try_before_update(&db_path, "1.2.0").unwrap().unwrap();
        assert!(copy.file_name().unwrap().to_string_lossy().starts_with("tapomo-1.1.1-"));
        assert_eq!(marker(&copy), Some("v1".into()));
        assert_eq!(list(&db_path).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_copy_for_a_fresh_install_and_only_the_newest_three_are_kept() {
        let dir = temp("prune");
        let db_path = dir.join("tapomo.db");
        drop(db::open(&db_path).unwrap());
        assert_eq!(try_before_update(&db_path, "1.2.0").unwrap(), None);
        with_data(&db_path, "x", None);
        // No stored version but data: an update from 1.0.2 or older.
        let copy = try_before_update(&db_path, "1.2.0").unwrap().unwrap();
        assert!(copy.file_name().unwrap().to_string_lossy().starts_with("tapomo-older-"));
        let backups = dir.join("backups");
        for d in ["2026-01-01", "2026-02-01", "2026-03-01"] {
            fs::write(backups.join(format!("tapomo-1.0.0-{d}.db")), b"x").unwrap();
        }
        prune(&backups);
        let left = list(&db_path);
        assert_eq!(left.len(), 3);
        assert!(!left.iter().any(|e| e.date == "2026-01-01"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_swaps_the_data_in_at_the_next_start_and_keeps_a_safety_copy() {
        let dir = temp("restore");
        let db_path = dir.join("tapomo.db");
        with_data(&db_path, "old", Some("1.1.1"));
        let saved = dir.join("saved.db");
        export(&db::open(&db_path).unwrap(), &saved, None).unwrap();
        let live = db::open(&db_path).unwrap();
        db::set_raw(&live, "marker", "new").unwrap();
        assert_eq!(inspect(&db_path, &saved).unwrap().app_version.as_deref(), Some("1.1.1"));
        prepare_restore(&live, &db_path, &saved).unwrap();
        // Nothing changed until the restart…
        assert_eq!(db::get_raw(&live, "marker").unwrap().as_deref(), Some("new"));
        drop(live);
        // …where the swap happens before opening, and the data from before is in the safety copy.
        assert!(apply_pending_restore(&db_path, "1.2.0"));
        assert_eq!(marker(&db_path).as_deref(), Some("old"));
        // Not an update: the restored data counts as last run by this version.
        let seen = db::get_raw(&db::open(&db_path).unwrap(), "last_seen_version").unwrap();
        assert_eq!(seen.as_deref(), Some("1.2.0"));
        let safety = list(&db_path).into_iter().find(|e| e.kind == "safety").unwrap();
        assert_eq!(marker(Path::new(&safety.path)).as_deref(), Some("new"));
        assert!(!apply_pending_restore(&db_path, "1.2.0"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_old_schema_copy_migrates_after_the_restore() {
        let dir = temp("old");
        let db_path = dir.join("tapomo.db");
        let old = dir.join("old.db");
        {
            let c = Connection::open(&old).unwrap();
            c.execute_batch(
                "CREATE TABLE apps (id INTEGER PRIMARY KEY, exe TEXT NOT NULL UNIQUE, alias TEXT);
                 CREATE TABLE bursts (id INTEGER PRIMARY KEY, app_id INTEGER NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, chars INTEGER NOT NULL, backspaces INTEGER NOT NULL, word_deletes INTEGER NOT NULL, peak_wpm REAL, best_streak INTEGER NOT NULL);
                 CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE exclusions (exe TEXT PRIMARY KEY);
                 INSERT INTO settings VALUES ('marker', 'ancient');
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        }
        let live = db::open(&db_path).unwrap();
        prepare_restore(&live, &db_path, &old).unwrap();
        drop(live);
        assert!(apply_pending_restore(&db_path, "1.2.0"));
        let migrated = db::open(&db_path).unwrap();
        assert_eq!(db::get_raw(&migrated, "marker").unwrap().as_deref(), Some("ancient"));
        assert_eq!(migrated.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), db::SCHEMA_VERSION);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_files_that_are_not_a_usable_tapomo_database() {
        let dir = temp("refuse");
        let db_path = dir.join("tapomo.db");
        let live = db::open(&db_path).unwrap();
        let junk = dir.join("junk.db");
        fs::write(&junk, b"this is not sqlite at all, just text, long enough to look like a header").unwrap();
        assert_eq!(inspect(&db_path, &junk).err(), Some(ERR_UNREADABLE));
        let other = dir.join("other.db");
        Connection::open(&other).unwrap().execute_batch("CREATE TABLE t(x); PRAGMA user_version = 3;").unwrap();
        assert_eq!(inspect(&db_path, &other).err(), Some(ERR_NOT_TAPOMO));
        let newer = dir.join("newer.db");
        export(&live, &newer, None).unwrap();
        Connection::open(&newer).unwrap().execute_batch(&format!("PRAGMA user_version = {};", db::SCHEMA_VERSION + 1)).unwrap();
        assert_eq!(inspect(&db_path, &newer).err(), Some(ERR_NEWER));
        assert_eq!(prepare_restore(&live, &db_path, &db_path).err(), Some(ERR_NOT_TAPOMO));
        assert!(!pending_restore(&db_path).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn encryption_follows_the_current_database_not_the_copy() {
        let dir = temp("enc");
        let db_path = dir.join("tapomo.db");
        with_data(&db_path, "plain-copy", Some("1.1.1"));
        let plain = dir.join("plain.db");
        export(&db::open(&db_path).unwrap(), &plain, None).unwrap();
        // Encrypt the live database, as the settings button does.
        {
            let conn = db::open(&db_path).unwrap();
            db::set_raw(&conn, "marker", "encrypted-now").unwrap();
            keystore::prepare(&conn, &db_path).unwrap();
        }
        assert!(keystore::finish_pending(&db_path).unwrap());
        let live = db::open(&db_path).unwrap();
        // A copy of the encrypted database opens with the same key only.
        let enc_copy = dir.join("enc.db");
        export(&live, &enc_copy, keystore::load(&db_path).unwrap().as_deref()).unwrap();
        assert!(Connection::open(&enc_copy).unwrap().query_row("SELECT COUNT(*) FROM settings", [], |r| r.get::<_, i64>(0)).is_err());
        // Restoring the plain copy into the encrypted database leaves it encrypted…
        prepare_restore(&live, &db_path, &plain).unwrap();
        drop(live);
        assert!(apply_pending_restore(&db_path, "1.2.0"));
        assert!(keystore::is_encrypted(&db_path));
        let raw = Connection::open(&db_path).unwrap();
        assert!(raw.query_row("SELECT COUNT(*) FROM settings", [], |r| r.get::<_, i64>(0)).is_err());
        drop(raw); // Windows cannot move a file that is still open
        assert_eq!(marker(&db_path).as_deref(), Some("plain-copy"));
        // …and so does restoring the encrypted copy.
        let live = db::open(&db_path).unwrap();
        prepare_restore(&live, &db_path, &enc_copy).unwrap();
        drop(live);
        assert!(apply_pending_restore(&db_path, "1.2.0"));
        assert_eq!(marker(&db_path).as_deref(), Some("encrypted-now"));
        let _ = fs::remove_dir_all(&dir);
    }
}
