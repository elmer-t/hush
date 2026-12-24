pub mod activity;
pub mod classify;
pub mod commands;
pub mod config;
pub mod db;
pub mod discover;
pub mod embed;
pub mod free_space;
pub mod graph;
pub mod image;
pub mod import;
pub mod locale;
pub mod markdown;
pub mod meaning;
pub mod retag;
pub mod safe_mode;
pub mod theme_files;
pub mod themes;
pub mod session;
pub mod spelling;

use std::time::Duration;

use tauri::{Emitter, Manager, RunEvent, WindowEvent};

use crate::commands::activity::ActivityPanel;
use crate::commands::discover::DiscoverJob;
use crate::commands::embeddings::Indexer;
use crate::commands::import::ImportJob;
use crate::commands::models::Downloads;
use crate::commands::window::{StartupWindow, KEPT_STATE};
use crate::commands::CLOSE_EVENT;
use crate::commands::vault::{ClosingTimings, FrontendLockTimings, report_lock_step, report_locked};
use crate::config::Config;
use crate::embed::models::ModelDirs;
use crate::session::{LockReason, Session};
use crate::spelling::Spelling;

const IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// How long the frontend gets to save pending edits before the app exits anyway.
const CLOSE_GRACE: Duration = Duration::from_secs(3);
/// After that, how much longer a command already waiting for the vault (a save) gets.
const CLOSE_SAVE_GRACE: Duration = Duration::from_secs(10);

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        // Geometry only, in plain JSON in the app config dir: no note data, readable before
        // unlock. The position is only restored when it is on a connected monitor.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(KEPT_STATE)
                .build(),
        )
        .manage(Session::default())
        .manage(ImportJob::default())
        .manage(DiscoverJob::default())
        .manage(ActivityPanel::default())
        .manage(Downloads::default())
        .manage(StartupWindow::default())
        .manage(crate::commands::opening::OpenTimings::default())
        .manage(ClosingTimings::default())
        .setup(|app| {
            let config_path = app.path().app_config_dir()?.join("config.json");
            let config = Config::new(config_path.clone());
            // `hush --safe-mode`: this run skips the custom theme, the way back in when a theme
            // made the window unusable (#255, #264).
            safe_mode::apply_start_argument(&config, std::env::args());
            let (all_cores, gpu_off, window_dark, window_bg) = {
                let c = config.get();
                // Before any vault opens: SQLCipher can't turn it off again (#153).
                db::set_memory_security(c.memory_security);
                (c.index_all_cores, c.index_gpu_off, c.window_dark, c.window_bg)
            };
            // Built in code since #255; the policy is the one of tauri.conf.json (#262).
            commands::window::build(app)?;
            // The window is created hidden and shown once the frontend has rendered (#239).
            commands::window::prepare(app.handle(), window_dark, window_bg.as_deref());
            app.manage(config);
            // Downloaded and imported models go to the local (not roaming) app data
            // folder: they are large, and per machine.
            let dirs = ModelDirs {
                bundled: app.path().resource_dir()?.join("models"),
                user: app.path().app_local_data_dir()?.join("models"),
            };
            app.manage(Spelling::new(app.path().resource_dir()?.join("dictionaries")));
            app.manage(Indexer::new(app.handle().clone(), dirs, all_cores, gpu_off));
            commands::activity::start_emitter(app.handle());

            if let Some(window) = app.get_webview_window("main") {
                window.set_title(&format!("Hush {}", app.package_info().version))?;
            }

            // Auto-lock runs here rather than in the webview, whose timers are throttled
            // while the window is hidden.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(IDLE_CHECK_INTERVAL);
                    // Announced before it waits for the vault, so the notes are hidden
                    // at once (#306).
                    let timings = handle.state::<Session>().lock_if_idle(&mut report_lock_step(&handle, LockReason::Idle));
                    if timings.is_some() {
                        report_locked(&handle, LockReason::Idle, &FrontendLockTimings::default(), timings);
                    }
                }
            });
            Ok(())
        })
        // Closing is handled here rather than with a webview close listener, which would
        // keep the window open forever if the page reloaded (as it does on lock).
        .on_window_event(|window, event| {
            let WindowEvent::CloseRequested { api, .. } = event else { return };
            commands::window::leave_full_screen(window);
            let app = window.app_handle();
            // `generation`, not `path`: it doesn't wait for the vault, which a compaction
            // can hold for minutes, and this runs on the main thread.
            if app.state::<Session>().generation() == 0 {
                return;
            }
            api.prevent_close();
            let _ = window.emit(CLOSE_EVENT, ());
            let app = app.clone();
            std::thread::spawn(move || {
                // The save the frontend starts now must not queue behind a search (#306).
                app.state::<Session>().stop_for_lock();
                std::thread::sleep(CLOSE_GRACE);
                // A save still waiting for the vault would be lost to the lock on exit,
                // which could take the vault first: let it finish, within reason.
                let session = app.state::<Session>();
                let until = std::time::Instant::now() + CLOSE_SAVE_GRACE;
                while session.foreground_waiting() && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(20));
                }
                app.exit(0);
            });
        })
        .invoke_handler(tauri::generate_handler![
            commands::about::third_party_notices,
            commands::locale::os_locale,
            commands::spelling::spell_languages,
            commands::spelling::check_words,
            commands::spelling::suggest_words,
            commands::spelling::personal_words,
            commands::spelling::add_personal_word,
            commands::spelling::remove_personal_word,
            commands::window::window_ready,
            commands::window::set_window_scheme,
            commands::vault::recent_vaults,
            commands::vault::forget_recent_vault,
            commands::vault::create_vault,
            commands::vault::open_vault,
            commands::opening::vault_shown,
            commands::vault::stop_for_lock,
            commands::vault::lock_vault,
            commands::vault::vault_status,
            commands::vault::vault_icon,
            commands::vault::set_vault_icon,
            commands::vault::touch,
            commands::vault::auto_lock_minutes,
            commands::vault::set_auto_lock_minutes,
            commands::vault::change_passphrase,
            commands::themes::theme_state,
            commands::themes::read_theme,
            commands::themes::keep_theme,
            commands::themes::create_starter_theme,
            commands::themes::open_themes_folder,
            commands::vault::memory_security,
            commands::vault::set_memory_security,
            commands::vault::vault_space,
            commands::vault::compact_vault,
            commands::vault::check_vault,
            commands::vault::rebuild_search_index,
            commands::vault::stop_vault_task,
            commands::vault::exit_app,
            commands::images::store_image,
            commands::images::store_image_file,
            commands::images::image_info,
            commands::images::read_image,
            commands::notes::folders,
            commands::notes::folder_sizes,
            commands::notes::folder_notes,
            commands::notes::sidebar_view,
            commands::notes::set_sidebar_view,
            commands::notes::sidebar_search_scope,
            commands::notes::set_sidebar_search_scope,
            commands::notes::sidebar_search_mode,
            commands::notes::set_sidebar_search_mode,
            commands::notes::confirm_trash,
            commands::notes::set_confirm_trash,
            commands::notes::create_note,
            commands::notes::open_note,
            commands::notes::save_note,
            commands::notes::rename_note,
            commands::notes::delete_note,
            commands::notes::recent_opened_notes,
            commands::notes::recent_opened_count,
            commands::notes::set_recent_opened_count,
            commands::notes::set_note_position,
            commands::notes::restore_position,
            commands::notes::set_restore_position,
            commands::notes::clear_recent_opened,
            commands::notes::recent_opened_collapsed,
            commands::notes::set_recent_opened_collapsed,
            commands::layout::last_opened_note,
            commands::layout::graph_scope,
            commands::layout::set_graph_scope,
            commands::layout::sidebar_folder,
            commands::layout::set_sidebar_folder,
            commands::notes::trash_note,
            commands::notes::trash_notes,
            commands::notes::move_notes,
            commands::notes::move_folder,
            commands::notes::edit_notes_metadata,
            commands::notes::set_read_status,
            commands::notes::trash_entries,
            commands::notes::trash_count,
            commands::notes::folder_contents,
            commands::notes::trash_folder,
            commands::notes::restore_folder,
            commands::notes::delete_trash_folder,
            commands::notes::restore_note,
            commands::notes::empty_trash,
            commands::notes::trash_days,
            commands::notes::set_trash_days,
            commands::notes::edit_frontmatter,
            commands::notes::default_author,
            commands::notes::set_default_author,
            commands::search::search_notes,
            commands::search::meaning_model_loaded,
            commands::search::search_facets,
            commands::search::attribute_values,
            commands::import::start_import,
            commands::import::cancel_import,
            commands::import::suggest_import_target,
            commands::import::import_target_notes,
            commands::import::import_rules,
            commands::import::set_import_rules,
            commands::import::default_import_rules,
            commands::import::test_import_rules,
            commands::embeddings::index_status,
            commands::embeddings::index_all_cores,
            commands::embeddings::set_index_all_cores,
            commands::embeddings::gpu_status,
            commands::embeddings::set_index_gpu,
            commands::embeddings::model_status,
            commands::embeddings::model_overview,
            commands::embeddings::set_embedding_model,
            commands::embeddings::recheck_models,
            commands::models::model_downloads,
            commands::models::download_model,
            commands::models::cancel_model_download,
            commands::models::import_model_files,
            commands::models::remove_model,
            commands::tags::tag_list,
            commands::tags::set_tag_description,
            commands::tags::tag_suggestions,
            commands::tags::accept_tag_suggestion,
            commands::tags::reject_tag_suggestion,
            commands::tags::suggestion_threshold,
            commands::tags::set_suggestion_threshold,
            commands::embeddings::related_notes,
            commands::links::backlinks,
            commands::links::outgoing_links,
            commands::links::resolve_link,
            commands::links::missing_links,
            commands::links::create_linked_note,
            commands::links::collapsed_sections,
            commands::links::set_section_collapsed,
            commands::links::graph,
            commands::discover::discover_tags,
            commands::discover::cancel_discover_tags,
            commands::discover::create_tag_from_group,
            commands::training::tag_training,
            commands::review::review_tag_suggestions,
            commands::review::accept_tag_suggestions,
            commands::review::reject_tag_suggestions,
            commands::review::retrain_tags,
            commands::activity::activity_status,
            commands::activity::set_activity_panel_open,
            commands::activity::note_internals,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                let session = app.state::<Session>();
                // Quitting doesn't wait minutes for a compaction or a search: `lock_with`
                // stops both first, and a stopped compaction leaves the vault as it was.
                let frontend = app.state::<ClosingTimings>().take();
                let timings = session.lock_with(&mut report_lock_step(app, LockReason::Close));
                // The window may no longer paint; the closing screen is up already.
                report_locked(app, LockReason::Close, &frontend, timings);
            }
        });
}
