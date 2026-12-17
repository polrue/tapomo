//! The floating Tapomo: a small transparent always-on-top window.
//!
//! It never takes focus (`WS_EX_NOACTIVATE`) and is click-through everywhere except
//! over Tapomo's body: a 40 ms poll compares the cursor with the body rectangle the page
//! reports and toggles `set_ignore_cursor_events`. The body can then be dragged; the
//! page reports pointer down/move/up and this module moves the window from the cursor.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::commands::{self, AppState};
use crate::i18n;
use tauri::menu::{CheckMenuItem, ContextMenu, Menu, MenuItem};
use crate::tracker::Shared;
use crate::{db, platform};

pub const LABEL: &str = "pet";
/// Logical size of the window.
const WIDTH: f64 = 210.0;
const HEIGHT: f64 = 210.0;
/// Logical gap to the screen edge in the default spot.
const MARGIN: f64 = 16.0;

const POLL: Duration = Duration::from_millis(40);
const POLL_HIDDEN: Duration = Duration::from_millis(250);
/// The cursor position is sent to the page (for the eyes) at most this often.
const CURSOR_EVERY: Duration = Duration::from_millis(50);
/// How often the poll checks that the window is still topmost.
const TOPMOST_EVERY: Duration = Duration::from_secs(2);

/// Body rectangle in physical px relative to the window's top-left, as reported by the page.
#[derive(Clone, Copy, Default)]
struct Hit {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// Device pixels per logical (CSS) pixel, to hand the cursor back in CSS px.
    scale: f64,
}

impl Hit {
    fn contains(&self, x: i32, y: i32) -> bool {
        let (x, y) = (f64::from(x), f64::from(y));
        self.w > 0.0 && x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Runtime state of the floating window, managed by Tauri.
#[derive(Default)]
pub struct PetRuntime {
    hit: Mutex<Hit>,
    /// Cursor offset inside the window when the drag began (physical px).
    drag: Mutex<Option<(i32, i32)>>,
    hwnd: AtomicIsize,
    /// Mirrors what was last passed to `set_ignore_cursor_events`.
    ignoring: AtomicBool,
    hover: AtomicBool,
}

#[derive(Serialize, Clone, Copy)]
struct CursorPayload {
    x: f64,
    y: f64,
}

/// Creates the (still hidden) pet window and starts the hit-test poll. Call once from `setup`.
pub fn create(app: &AppHandle, saved: Option<(i32, i32)>) -> tauri::Result<()> {
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("pet.html".into()))
        .title("Tapomo")
        .inner_size(WIDTH, HEIGHT)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .build()?;

    let runtime = PetRuntime { ignoring: AtomicBool::new(true), ..Default::default() };
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        platform::make_noactivate(hwnd.0 as isize);
        runtime.hwnd.store(hwnd.0 as isize, Ordering::Relaxed);
    }
    let _ = window.set_ignore_cursor_events(true);
    app.manage(runtime);

    place(app, &window, saved);
    spawn_poll(app.clone());
    log::info!("pet window created");
    Ok(())
}

/// Moves the window to the saved spot (clamped on-screen) or the default bottom-right corner.
fn place(app: &AppHandle, window: &WebviewWindow, saved: Option<(i32, i32)>) {
    let Ok(size) = window.outer_size() else { return };
    let (w, h) = (size.width as i32, size.height as i32);
    let pos = saved.and_then(|(x, y)| clamp_on_screen(app, x, y, w, h)).unwrap_or_else(|| default_pos(app, window, w, h));
    let _ = window.set_position(PhysicalPosition::new(pos.0, pos.1));
}

/// Keeps a saved position visible if monitors changed; `None` when it is nowhere near a screen.
fn clamp_on_screen(app: &AppHandle, x: i32, y: i32, w: i32, h: i32) -> Option<(i32, i32)> {
    let (cx, cy) = (x + w / 2, y + h / 2);
    let monitors = app.available_monitors().ok()?;
    let m = monitors.iter().find(|m| {
        let (p, s) = (m.position(), m.size());
        cx >= p.x && cx < p.x + s.width as i32 && cy >= p.y && cy < p.y + s.height as i32
    })?;
    let (p, s) = (m.position(), m.size());
    let max_x = (p.x + s.width as i32 - w).max(p.x);
    let max_y = (p.y + s.height as i32 - h).max(p.y);
    Some((x.clamp(p.x, max_x), y.clamp(p.y, max_y)))
}

/// Bottom-right of the primary monitor's work area (above the taskbar).
fn default_pos(app: &AppHandle, window: &WebviewWindow, w: i32, h: i32) -> (i32, i32) {
    let margin = (MARGIN * window.scale_factor().unwrap_or(1.0)).round() as i32;
    let area = platform::primary_work_area().or_else(|| {
        let m = app.primary_monitor().ok().flatten()?;
        let (p, s) = (m.position(), m.size());
        Some((p.x, p.y, p.x + s.width as i32, p.y + s.height as i32))
    });
    match area {
        Some((_, _, right, bottom)) => (right - w - margin, bottom - h - margin),
        None => (margin, margin),
    }
}

/// Shows or hides the window from the `show_pet` setting and the fullscreen flag.
pub fn sync(app: &AppHandle, shared: &Shared) {
    let show = shared.show_pet.load(Ordering::Relaxed);
    let fullscreen = shared.fullscreen.load(Ordering::Relaxed);
    let snoozed = shared.pet_snoozed.load(Ordering::Relaxed);
    let visible = show && !fullscreen && !snoozed;
    // The reason can change while the pet stays hidden (e.g. setting turned off during a snooze).
    let _ = app.emit("tapomo://pet-state", pet_state_of(shared));
    if shared.pet_visible.swap(visible, Ordering::Relaxed) == visible {
        return;
    }
    let gen = shared.pet_hide_gen.fetch_add(1, Ordering::Relaxed) + 1;
    if let Some(window) = app.get_webview_window(LABEL) {
        if visible {
            let _ = window.show();
            // Showing a window can drop it below the others (seen on the store build).
            if let Some(rt) = app.try_state::<PetRuntime>() {
                platform::set_topmost(rt.hwnd.load(Ordering::Relaxed));
            }
        } else if fullscreen {
            // A game or presentation just took the screen: no animation over it.
            let _ = window.hide();
        } else {
            // pet.js sinks Tapomo under the ground on `pet-state`; hide the window once it is done.
            hide_after_animation(app.clone(), gen);
        }
    }
    if visible {
        log::info!("pet shown");
    } else {
        let reason = if !show {
            "setting off"
        } else if snoozed {
            "hidden for an hour"
        } else {
            "fullscreen app"
        };
        log::info!("pet hidden ({reason})");
        // A hidden pet must not stay "grabbed".
        if let Some(rt) = app.try_state::<PetRuntime>() {
            *lock(&rt.drag) = None;
            rt.hover.store(false, Ordering::Relaxed);
        }
    }
}

/// Length of the going-under animation in pet.js (sink, ground line shrinks, ripple).
const HIDE_ANIM: Duration = Duration::from_millis(2400);

/// Hides the pet window after the going-under animation, unless it was shown again meanwhile.
fn hide_after_animation(app: AppHandle, gen: u32) {
    let _ = std::thread::Builder::new().name("tapomo-pet-hide".into()).spawn(move || {
        std::thread::sleep(HIDE_ANIM);
        let Some(state) = app.try_state::<AppState>() else { return };
        let shared = &state.shared;
        if shared.pet_hide_gen.load(Ordering::Relaxed) != gen || shared.pet_visible.load(Ordering::Relaxed) {
            return;
        }
        if let Some(window) = app.get_webview_window(LABEL) {
            let _ = window.hide();
        }
    });
}

/// Whether the floating Tapomo is on screen and, if not, why (for the main window's header).
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct PetState {
    pub visible: bool,
    /// `None` when visible, else `"setting"`, `"hour"` or `"fullscreen"` (in that priority).
    pub reason: Option<&'static str>,
    /// For `"hour"`: when the hide ends, in ms since the Unix epoch.
    pub until_ms: Option<u64>,
}

fn pet_state_of(shared: &Shared) -> PetState {
    let reason = if !shared.show_pet.load(Ordering::Relaxed) {
        Some("setting")
    } else if shared.pet_snoozed.load(Ordering::Relaxed) {
        Some("hour")
    } else if shared.fullscreen.load(Ordering::Relaxed) {
        Some("fullscreen")
    } else {
        None
    };
    let until = shared.snooze_until_ms.load(Ordering::Relaxed);
    PetState { visible: reason.is_none(), reason, until_ms: (reason == Some("hour") && until > 0).then_some(until) }
}

#[tauri::command]
pub fn get_pet_state(state: tauri::State<AppState>) -> PetState {
    pet_state_of(&state.shared)
}

/// "Come out now" in the main window: ends a running 1-hour hide.
#[tauri::command]
pub fn pet_cancel_snooze(app: AppHandle, state: tauri::State<AppState>) {
    cancel_snooze(&state.shared);
    sync(&app, &state.shared);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ------------------------------------------------------------- hit-testing

fn spawn_poll(app: AppHandle) {
    let spawned = std::thread::Builder::new().name("tapomo-pet".into()).spawn(move || {
        let mut last_cursor = (i32::MIN, i32::MIN);
        let mut last_sent = Instant::now();
        let mut last_topmost = Instant::now();
        loop {
            let visible = app.try_state::<AppState>().is_some_and(|s| s.shared.pet_visible.load(Ordering::Relaxed));
            if !visible {
                std::thread::sleep(POLL_HIDDEN);
                continue;
            }
            std::thread::sleep(POLL);
            poll_once(&app, &mut last_cursor, &mut last_sent);
            if last_topmost.elapsed() >= TOPMOST_EVERY {
                last_topmost = Instant::now();
                keep_on_top(&app);
            }
        }
    });
    if let Err(e) = spawned {
        log::error!("could not start pet hit-test thread: {e}");
    }
}

/// The store build was seen ending up below normal windows: re-assert "always on top" when it is lost.
fn keep_on_top(app: &AppHandle) {
    let Some(rt) = app.try_state::<PetRuntime>() else { return };
    let hwnd = rt.hwnd.load(Ordering::Relaxed);
    if hwnd != 0 && !platform::is_topmost(hwnd) {
        log::warn!("pet window lost always-on-top; restoring it");
        platform::set_topmost(hwnd);
    }
}

fn poll_once(app: &AppHandle, last_cursor: &mut (i32, i32), last_sent: &mut Instant) {
    let Some(rt) = app.try_state::<PetRuntime>() else { return };
    let Some(window) = app.get_webview_window(LABEL) else { return };
    let Some(cur) = platform::cursor_pos() else { return };
    let Some(rect) = platform::window_rect(rt.hwnd.load(Ordering::Relaxed)) else { return };
    let hit = *lock(&rt.hit);
    let rel = (cur.0 - rect.0, cur.1 - rect.1);
    let dragging = lock(&rt.drag).is_some();
    let inside = dragging || hit.contains(rel.0, rel.1);

    // Only touch the window when the answer changes.
    if rt.ignoring.swap(!inside, Ordering::Relaxed) == inside {
        let _ = window.set_ignore_cursor_events(!inside);
    }
    // The page cannot see the pointer while the window is click-through, so hover comes from here.
    if rt.hover.swap(inside, Ordering::Relaxed) != inside {
        let _ = app.emit_to(LABEL, "tapomo://pet-hover", inside);
    }
    // The eyes only follow the direction: far from Tapomo a small move changes nothing visible, so it is
    // not worth waking the page (each event costs it a style pass). Threshold ~1/30 of the distance.
    let moved = (f64::from(cur.0) - f64::from(last_cursor.0)).hypot(f64::from(cur.1) - f64::from(last_cursor.1)); // first time: last is i32::MIN
    let away = f64::from(rel.0 - (rect.2 - rect.0) / 2).hypot(f64::from(rel.1 - (rect.3 - rect.1) / 2));
    if moved >= (away / 30.0).max(3.0) && last_sent.elapsed() >= CURSOR_EVERY {
        *last_cursor = cur;
        *last_sent = Instant::now();
        let scale = if hit.scale > 0.0 { hit.scale } else { 1.0 };
        let payload = CursorPayload { x: f64::from(rel.0) / scale, y: f64::from(rel.1) / scale };
        let _ = app.emit_to(LABEL, "tapomo://cursor", payload);
    }
}

/// The page reports Tapomo's body rectangle (CSS px, relative to the window) and the device pixel ratio.
#[tauri::command]
pub fn pet_set_hit(rt: tauri::State<PetRuntime>, x: f64, y: f64, w: f64, h: f64, dpr: f64) {
    let dpr = if dpr.is_finite() && dpr > 0.0 { dpr } else { 1.0 };
    *lock(&rt.hit) = Hit { x: x * dpr, y: y * dpr, w: w * dpr, h: h * dpr, scale: dpr };
}

// ---------------------------------------------------------------- dragging

#[tauri::command]
pub fn pet_drag_start(app: AppHandle, rt: tauri::State<PetRuntime>) {
    let (Some(cur), Some(rect)) = (platform::cursor_pos(), platform::window_rect(rt.hwnd.load(Ordering::Relaxed))) else {
        return;
    };
    *lock(&rt.drag) = Some((cur.0 - rect.0, cur.1 - rect.1));
    if rt.ignoring.swap(false, Ordering::Relaxed) {
        if let Some(window) = app.get_webview_window(LABEL) {
            let _ = window.set_ignore_cursor_events(false);
        }
    }
}

/// Follows the cursor, keeping Tapomo's body inside the work area of the monitor under it.
#[tauri::command]
pub fn pet_drag_move(app: AppHandle, rt: tauri::State<PetRuntime>) {
    let Some((off_x, off_y)) = *lock(&rt.drag) else { return };
    let Some(cur) = platform::cursor_pos() else { return };
    let Some(rect) = platform::window_rect(rt.hwnd.load(Ordering::Relaxed)) else { return };
    let hit = *lock(&rt.hit);
    let (mut x, mut y) = (cur.0 - off_x, cur.1 - off_y);
    if let Some((l, t, r, b)) = platform::work_area_at(cur.0, cur.1) {
        // Horizontally and at the bottom the body must stay on screen; the top edge keeps
        // the whole window (and so the speech bubble) visible.
        let (hx, hy, hw, hh) = (hit.x as i32, hit.y as i32, hit.w as i32, hit.h as i32);
        x = x.clamp(l - hx, (r - hx - hw).max(l - hx));
        y = y.clamp(t, (b - hy - hh).max(t));
    }
    if (x, y) != (rect.0, rect.1) {
        if let Some(window) = app.get_webview_window(LABEL) {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
    }
}

/// Ends the drag and remembers where Tapomo was left.
#[tauri::command]
pub fn pet_drag_end(rt: tauri::State<PetRuntime>, state: tauri::State<AppState>) {
    if lock(&rt.drag).take().is_none() {
        return;
    }
    let Some(rect) = platform::window_rect(rt.hwnd.load(Ordering::Relaxed)) else { return };
    match state.db.lock() {
        Ok(conn) => {
            if let Err(e) = db::set_pet_pos(&conn, rect.0, rect.1) {
                log::error!("could not save pet position: {e}");
            }
        }
        Err(_) => log::error!("database lock poisoned"),
    }
}

// ------------------------------------------------------------ mouse actions

/// Double-click: open or focus the main window.
#[tauri::command]
pub fn pet_open_main(app: AppHandle) {
    crate::show_main(&app);
}

/// Click on the «Mira el armario» bubble: open the main window at the wardrobe.
#[tauri::command]
pub fn pet_open_wardrobe(app: AppHandle) {
    crate::show_main(&app);
    let _ = app.emit_to("main", "tapomo://goto", "wardrobe");
}

/// Click on the «Mira las novedades» bubble: open the main window and show its «Novedades» card again.
#[tauri::command]
pub fn pet_open_news(app: AppHandle) {
    crate::show_main(&app);
    let _ = app.emit_to("main", "tapomo://whats-new", app.package_info().version.to_string());
}

/// The main window asks the pet for a short thank-you bubble (e.g. after «Sí, ábreme con Windows»).
#[tauri::command]
pub fn pet_thanks(app: AppHandle) {
    let _ = app.emit_to(LABEL, "tapomo://pet-thanks", ());
}

/// How many times the hover hint has been shown; it is shown the first 3 times only.
const HINT_TIMES: u32 = 3;

/// `true` (and counted) while the hover hint still has to be shown.
#[tauri::command]
pub fn pet_hint(state: tauri::State<AppState>) -> bool {
    let Ok(conn) = state.db.lock() else { return false };
    let shown: u32 = db::get_raw(&conn, "pet_hint_count").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0);
    if shown >= HINT_TIMES {
        return false;
    }
    let _ = db::set_raw(&conn, "pet_hint_count", &(shown + 1).to_string());
    true
}

// ------------------------------------------------------------ after an update

/// The version to celebrate (set at startup when this run is the first one on a new version); the pet
/// page takes it once with `pet_update_moment`.
#[derive(Default)]
pub struct UpdateMoment(pub Mutex<Option<String>>);

/// Setting holding the version whose «Novedades» card the main window still has to show. Persistent (unlike
/// the pet's moment) because Tapomo often runs for hours or days with only the pet before the window opens.
const WHATS_NEW_KEY: &str = "whats_new_pending";

/// Whether the pet plays its «after update» animation. `stored` is the last version that ran (empty or
/// missing for versions up to 1.0.2, which never stored it), `has_data` whether the database already
/// holds usage: with no stored version, data means an update from an older release, no data a fresh install.
pub fn is_update(stored: Option<&str>, running: &str, has_data: bool) -> bool {
    match stored.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => v != running,
        None => has_data,
    }
}

/// Startup: compares the running version with `last_seen_version`, remembers the running one and, if this
/// is the first run after an update, keeps it pending for the pet.
pub fn check_update(app: &AppHandle, conn: &rusqlite::Connection) {
    let running = app.package_info().version.to_string();
    let stored = db::get_raw(conn, "last_seen_version").ok().flatten();
    // Testing aid: TAPOMO_UPDATE_MOMENT=1 replays the moment without a new version.
    if std::env::var_os("TAPOMO_UPDATE_MOMENT").is_some() {
        if let Some(m) = app.try_state::<UpdateMoment>() {
            *m.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(running.clone());
        }
        // "replay": the main window shows the newest «Novedades» card even on a build without its own entry.
        let _ = db::set_raw(conn, WHATS_NEW_KEY, REPLAY);
    }
    if stored.as_deref() == Some(running.as_str()) {
        return;
    }
    let has_data = conn.query_row("SELECT EXISTS(SELECT 1 FROM bursts) OR EXISTS(SELECT 1 FROM xp_events)", [], |r| r.get::<_, bool>(0)).unwrap_or(false);
    if is_update(stored.as_deref(), &running, has_data) {
        if let Some(m) = app.try_state::<UpdateMoment>() {
            *m.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(running.clone());
        }
        let _ = db::set_raw(conn, WHATS_NEW_KEY, &running);
    }
    let _ = db::set_raw(conn, "last_seen_version", &running);
}

/// Pending value set by TAPOMO_UPDATE_MOMENT (testing aid), valid on any version.
const REPLAY: &str = "replay";

/// The stored pending version counts only while it is the running one (a skipped version has no card).
pub fn pending_for(stored: Option<&str>, running: &str) -> Option<String> {
    stored.map(str::trim).filter(|v| !v.is_empty() && (*v == running || *v == REPLAY)).map(str::to_owned)
}

/// The main window asks at startup: `Some(version)` while its «Novedades» card has not been shown yet.
#[tauri::command]
pub fn whats_new_pending(app: AppHandle, state: tauri::State<AppState>) -> Option<String> {
    let conn = state.db.lock().ok()?;
    let stored = db::get_raw(&conn, WHATS_NEW_KEY).ok().flatten();
    let pending = pending_for(stored.as_deref(), &app.package_info().version.to_string());
    if pending.is_none() && stored.as_deref().is_some_and(|v| !v.is_empty()) {
        let _ = db::set_raw(&conn, WHATS_NEW_KEY, "");
    }
    pending
}

/// The card was shown: never again for this update.
#[tauri::command]
pub fn whats_new_done(state: tauri::State<AppState>) {
    if let Ok(conn) = state.db.lock() {
        let _ = db::set_raw(&conn, WHATS_NEW_KEY, "");
    }
}

/// The pet page asks on load: `Some(version)` exactly once after an update, `None` otherwise.
#[tauri::command]
pub fn pet_update_moment(moment: tauri::State<UpdateMoment>) -> Option<String> {
    moment.0.lock().ok()?.take()
}

#[cfg(test)]
mod update_tests {
    use super::is_update;

    #[test]
    fn plays_only_on_the_first_run_after_an_update() {
        assert!(!is_update(Some("1.1.0"), "1.1.0", true), "same version: nothing");
        assert!(is_update(Some("1.0.2"), "1.1.0", true), "stored and different: update");
        assert!(is_update(Some("1.0.2"), "1.1.0", false), "stored wins over the data check");
        assert!(is_update(None, "1.1.0", true), "never stored but with usage: coming from <= 1.0.2");
        assert!(is_update(Some("  "), "1.1.0", true), "blank counts as never stored");
        assert!(!is_update(None, "1.1.0", false), "fresh install: nothing");
        assert!(!is_update(Some(""), "1.1.0", false));
    }

    #[test]
    fn pending_only_for_the_running_version() {
        use super::pending_for;
        assert_eq!(pending_for(Some("1.1.0"), "1.1.0").as_deref(), Some("1.1.0"));
        assert_eq!(pending_for(Some("1.0.2"), "1.1.0"), None, "stale: skipped a version");
        assert_eq!(pending_for(Some(""), "1.1.0"), None, "cleared");
        assert_eq!(pending_for(None, "1.1.0"), None);
        assert_eq!(pending_for(Some("replay"), "1.0.2").as_deref(), Some("replay"), "testing aid on any version");
    }
}

/// Right-click: native context menu on the pet window.
#[tauri::command]
pub fn pet_menu(app: AppHandle, state: tauri::State<AppState>) -> Result<(), String> {
    let settings = state.db.lock().map_err(|_| "database lock poisoned".to_string()).and_then(|c| db::get_settings(&c).map_err(|e| e.to_string()))?;
    let lang = i18n::resolve(&settings.language);
    let tr = |k: &str| i18n::tr(lang, k);
    let open = MenuItem::with_id(&app, "pet_open", tr("pet.menu.open"), true, None::<&str>).map_err(|e| e.to_string())?;
    let leagues = MenuItem::with_id(&app, "pet_leagues", tr("pet.menu.leagues"), true, None::<&str>).map_err(|e| e.to_string())?;
    let news = MenuItem::with_id(&app, "pet_news", tr("pet.menu.news"), true, None::<&str>).map_err(|e| e.to_string())?;
    let say = MenuItem::with_id(&app, "pet_say", tr("pet.menu.say"), true, None::<&str>).map_err(|e| e.to_string())?;
    let hour = MenuItem::with_id(&app, "pet_hide_hour", tr("pet.menu.hide_hour"), true, None::<&str>).map_err(|e| e.to_string())?;
    let hide = MenuItem::with_id(&app, "pet_hide", tr("pet.menu.hide"), true, None::<&str>).map_err(|e| e.to_string())?;
    let pause = CheckMenuItem::with_id(&app, "pet_pause", tr("pet.menu.pause"), true, settings.paused, None::<&str>).map_err(|e| e.to_string())?;
    let menu = Menu::with_items(&app, &[&open, &leagues, &news, &say, &hour, &hide, &pause]).map_err(|e| e.to_string())?;
    // A newer version is known: «Actualizar a la versión X» (the Store build: opens the Store) goes on top.
    if let Some(v) = crate::updater::menu_version(&app) {
        let label = if crate::packaged::is_packaged() { tr("pet.menu.update_store") } else { tr("pet.menu.update").replace("{v}", &v) };
        let update = MenuItem::with_id(&app, "pet_update", label, true, None::<&str>).map_err(|e| e.to_string())?;
        let sep = tauri::menu::PredefinedMenuItem::separator(&app).map_err(|e| e.to_string())?;
        menu.prepend(&update).and_then(|()| menu.insert(&sep, 1)).map_err(|e| e.to_string())?;
    }
    let window = app.get_webview_window(LABEL).ok_or("pet window missing")?.as_ref().window();
    menu.popup(window).map_err(|e| e.to_string())
}

/// Handles the pet menu entries (ids start with `pet_`).
pub fn on_menu_event(app: &AppHandle, id: &str) {
    match id {
        "pet_open" => crate::show_main(app),
        "pet_leagues" => {
            crate::show_main(app);
            let _ = app.emit_to("main", "tapomo://goto", "league");
        }
        "pet_news" => pet_open_news(app.clone()),
        "pet_say" => {
            let _ = app.emit_to(LABEL, "tapomo://pet-say", ());
        }
        "pet_hide_hour" => snooze(app, Duration::from_secs(3600)),
        "pet_hide" => commands::set_show_pet(app, false),
        "pet_pause" => commands::toggle_pause(app),
        "pet_update" => crate::updater::pet_update(app),
        _ => {}
    }
}

/// Hides the pet for `dur` (kept in memory only: a restart brings it back).
fn snooze(app: &AppHandle, dur: Duration) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let gen = state.shared.snooze_gen.fetch_add(1, Ordering::Relaxed) + 1;
    state.shared.snooze_until_ms.store(now_ms() + dur.as_millis() as u64, Ordering::Relaxed);
    state.shared.pet_snoozed.store(true, Ordering::Relaxed);
    sync(app, &state.shared);
    let app = app.clone();
    let _ = std::thread::Builder::new().name("tapomo-snooze".into()).spawn(move || {
        std::thread::sleep(dur);
        let Some(state) = app.try_state::<AppState>() else { return };
        if state.shared.snooze_gen.load(Ordering::Relaxed) == gen {
            state.shared.pet_snoozed.store(false, Ordering::Relaxed);
            state.shared.snooze_until_ms.store(0, Ordering::Relaxed);
            sync(&app, &state.shared);
        }
    });
}

/// Cancels a running snooze (the user turned Tapomo on again by hand).
pub fn cancel_snooze(shared: &Shared) {
    shared.snooze_gen.fetch_add(1, Ordering::Relaxed);
    shared.pet_snoozed.store(false, Ordering::Relaxed);
    shared.snooze_until_ms.store(0, Ordering::Relaxed);
}
