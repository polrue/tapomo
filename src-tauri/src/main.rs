#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backup;
mod badges;
mod catalog;
mod commands;
mod corrections;
mod db;
mod hook;
mod i18n;
mod keystore;
mod league;
mod lessons;
mod event;
mod notify;
mod packaged;
mod password;
mod pet;
mod pet_tip;
mod platform;
mod records;
mod shortcuts;
mod social;
mod supporter;
mod tracker;
mod updater;
mod weekly;
mod xp;

use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

use commands::{AppState, TrayItems};
use tracker::Shared;

/// A hidden main window asks WebView2 for less memory (it frees or compresses what it can); shown again,
/// it goes back to normal. Best effort: nothing visible changes and errors are ignored.
#[cfg(windows)]
fn webview_memory_low(window: &tauri::WebviewWindow, low: bool) {
    let _ = window.with_webview(move |wv| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        };
        use windows_core_wv2::Interface;
        let level = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
        // SAFETY: COM calls on the webview's own controller, made on the thread Tauri runs this closure on.
        unsafe {
            if let Ok(core) = wv.controller().CoreWebView2() {
                if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                    if let Err(e) = core19.SetMemoryUsageTargetLevel(level) {
                        log::warn!("webview memory level: {e}");
                    }
                }
            }
        }
    });
}
#[cfg(not(windows))]
fn webview_memory_low(_window: &tauri::WebviewWindow, _low: bool) {}

pub(crate) fn show_main(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else { return };
    webview_memory_low(&window, false);
    if let Some(state) = app.try_state::<AppState>() {
        state.shared.window_visible.store(true, Ordering::Relaxed);
    }
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Rotating log file in the app log dir (about 1 MB each, the current one plus one older).
/// Nothing that identifies a key is ever logged; see the `log::` calls.
fn log_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri_plugin_log::{RotationStrategy, Target, TargetKind};
    let level = if cfg!(debug_assertions) { log::LevelFilter::Debug } else { log::LevelFilter::Info };
    let mut targets = vec![Target::new(TargetKind::LogDir { file_name: Some("tapomo".into()) })];
    if cfg!(debug_assertions) {
        targets.push(Target::new(TargetKind::Stdout));
    }
    tauri_plugin_log::Builder::new()
        .targets(targets)
        .level(level)
        .max_file_size(1_000_000)
        .rotation_strategy(RotationStrategy::KeepSome(2))
        .build()
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(log_plugin())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .invoke_handler(tauri::generate_handler![
            commands::get_summary,
            commands::get_daily_goal,
            commands::get_xp,
            commands::get_event,
            commands::ack_xp,
            commands::swap_challenge,
            commands::extend_challenge,
            commands::get_badges,
            commands::mark_badges_seen,
            commands::get_league,
            commands::ack_league,
            commands::get_weekly_letter,
            commands::get_shortcuts,
            commands::get_records,
            commands::speed_summary,
            commands::top_peak,
            commands::discard_top_peak,
            commands::save_lesson,
            commands::get_lessons_progress,
            commands::get_hard_keys,
            commands::get_hard_bigrams,
            commands::top_corrected_keys,
            commands::get_shortcut_tip,
            commands::mark_shortcut_known,
            commands::get_shortcut_album,
            commands::get_week_summary,
            commands::social_get,
            commands::social_set,
            commands::get_encrypted,
            commands::encrypt_database,
            commands::redeem_supporter,
            commands::get_supporter,
            commands::get_heatmap,
            commands::get_apps,
            commands::set_alias,
            commands::get_settings,
            commands::set_settings,
            commands::list_exclusions,
            commands::add_exclusion,
            commands::remove_exclusion,
            commands::open_logs_dir,
            commands::get_pet_tip,
            commands::pet_trace,
            commands::fit_window,
            commands::is_store_build,
            backup::list_backups,
            backup::save_backup,
            backup::pick_backup,
            backup::restore_backup,
            updater::check_update,
            updater::install_update,
            updater::pet_update_notice,
            pet::pet_set_hit,
            pet::pet_drag_start,
            pet::pet_drag_move,
            pet::pet_drag_end,
            pet::pet_open_main,
            pet::pet_open_news,
            pet::pet_open_wardrobe,
            pet::pet_hint,
            pet::pet_update_moment,
            pet::whats_new_pending,
            pet::whats_new_done,
            pet::pet_thanks,
            commands::autostart_ask_due,
            commands::autostart_ask_answer,
            pet::pet_menu,
            pet::get_pet_state,
            pet::pet_cancel_snooze,
        ])
        .on_menu_event(|app, event| {
            if let Some(id) = event.id().as_ref().strip_prefix("pet_") {
                pet::on_menu_event(app, &format!("pet_{id}"));
            }
        })
        .on_window_event(|window, event| {
            // Closing only hides: the app keeps measuring from the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if window.label() != "main" {
                    return;
                }
                let _ = window.hide();
                if let Some(w) = window.app_handle().get_webview_window("main") {
                    webview_memory_low(&w, true);
                }
                if let Some(state) = window.app_handle().try_state::<AppState>() {
                    state.shared.window_visible.store(false, Ordering::Relaxed);
                }
            }
        })
        .setup(|app| {
            log::info!("Tapomo {} starting", app.package_info().version);
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db_path = data_dir.join("tapomo.db");
            // «Recuperar copia» left a restored database ready: swap it in before anything opens the file.
            let restored = backup::apply_pending_restore(&db_path, &app.package_info().version.to_string());
            // "Cifrar la base de datos" left an encrypted copy ready: swap it in before opening.
            match keystore::finish_pending(&db_path) {
                Ok(true) => log::info!("database is now encrypted"),
                Ok(false) => {}
                Err(e) => log::error!("could not finish encrypting the database: {e}"),
            }
            // First run of a new version: keep a copy of the data as it is, before `open` migrates it.
            if !restored {
                backup::before_update(&db_path, &app.package_info().version.to_string());
            }
            log::info!("database: {}", db_path.display());
            let conn = db::open(&db_path)?;
            commands::count_launch(&conn);
            let mut settings = db::get_settings(&conn)?;
            // The Store package keeps the stored setting in step with its StartupTask, which the
            // user can also switch from Windows (and which starts off).
            if packaged::is_packaged() {
                let on = packaged::startup_enabled();
                if settings.autostart != on {
                    settings.autostart = on;
                    db::set_settings(&conn, &settings)?;
                }
            }

            // Autostart defaults to ON, but only the installed app should register itself. The Store
            // package starts with Windows only once the user turns it on (StartupTask, Store policy).
            if !cfg!(debug_assertions) && !packaged::is_packaged() && settings.autostart && !app.autolaunch().is_enabled().unwrap_or(false) {
                if let Err(e) = app.autolaunch().enable() {
                    log::warn!("could not enable autostart: {e}");
                }
            }

            let (tx, rx) = mpsc::channel();
            let shared = Arc::new(Shared::default());
            tracker::spawn(app.handle().clone(), db_path, rx, shared.clone());
            // Parse the shortcut catalogue now, not on the first shortcut inside the keyboard hook.
            let _ = catalog::known_combo(0, 0);
            hook::start(tx.clone());
            password::start();
            shared.show_pet.store(settings.show_pet, Ordering::Relaxed);
            let pet_pos = db::get_pet_pos(&conn).ok().flatten();
            app.manage(pet::UpdateMoment::default());
            app.manage(updater::Notice::default());
            pet::check_update(app.handle(), &conn);
            app.manage(AppState { db: Mutex::new(conn), tx, shared: shared.clone() });
            // After `manage`: the pet page asks for the settings as soon as it loads.
            pet::create(app.handle(), pet_pos)?;
            pet::sync(app.handle(), &shared);

            let lang = i18n::resolve(&settings.language);
            let open = MenuItem::with_id(app, "open", i18n::tr(lang, "tray.open"), true, None::<&str>)?;
            let show_pet = CheckMenuItem::with_id(app, "show_pet", i18n::tr(lang, "tray.show_pet"), true, settings.show_pet, None::<&str>)?;
            let pause = CheckMenuItem::with_id(app, "pause", i18n::tr(lang, "tray.pause"), true, settings.paused, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", i18n::tr(lang, "tray.quit"), true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &show_pet, &pause, &quit])?;
            app.manage(TrayItems { open, show_pet, pause, quit });

            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("Tapomo")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show_main(app),
                    "pause" => commands::toggle_pause(app),
                    "show_pet" => commands::toggle_show_pet(app),
                    "quit" => commands::quit(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

            updater::spawn(app.handle().clone());

            // Autostart launches with --minimized (the Store package: through its StartupTask) and
            // stays in the tray; opening Tapomo by hand (Start menu, installer) shows the window.
            if !std::env::args().any(|a| a == "--minimized") && !packaged::launched_at_startup() {
                show_main(app.handle());
            } else if let Some(w) = app.get_webview_window("main") {
                webview_memory_low(&w, true);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| eprintln!("error while running Tapomo: {e}"));
}
