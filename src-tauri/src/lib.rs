//! Starts the desktop app and exposes a short list of commands to the interface.

pub mod backend;
mod backup_schedule;
pub mod backups;
mod chosen_files;
pub mod claude;
pub mod command_names;
pub mod commands;
pub mod cron;
mod download;
pub mod health;
pub mod outside;
mod show;
#[cfg(feature = "smoke-test")]
mod smoke_test;
pub mod update_runs;
pub mod updates;
mod upload;
pub mod uptime;
pub mod views;

use std::sync::Arc;

use tauri::{DragDropEvent, Emitter, Manager, UserAttentionType, WindowEvent};
use tokio::sync::broadcast::{Receiver, error::RecvError};

use backend::Backend;
use chosen_files::ChosenFiles;
use claude::Claude;
use commands::Started;
use updates::Updates;

#[cfg(all(feature = "fake-adapters", not(debug_assertions)))]
compile_error!("fake adapters must never be part of a release build");

/// Tells the interface to read the list of sites again.
const SITES_CHANGED: &str = "sites-changed";
/// Tells the interface to read the backups again.
const BACKUPS_CHANGED: &str = "backups-changed";
/// The same, but not for the progress of one that runs.
const BACKUP_ENDED: &str = "backup-ended";
/// Tells the interface to read which websites are up again.
const UPTIME_CHANGED: &str = "uptime-changed";
/// Claude asked for something, so its history is longer.
const CLAUDE_ASKED: &str = "claude-asked";
/// Tells the interface to read when sites last ran their tasks again.
const CRON_CHANGED: &str = "cron-changed";

/// Tells the interface to read the health of the sites again.
const HEALTH_CHANGED: &str = "health-changed";

/// Tells the interface to read how updates of sites go again.
const UPDATE_RUNS_CHANGED: &str = "update-runs-changed";

/// The same, but not for the progress of one that runs.
const AUTO_UPDATES_CHANGED: &str = "auto-updates-changed";

/// The user dropped files on the window.
const FILES_DROPPED: &str = "files-dropped";

/// Opens the main window and runs until the user quits.
///
/// Every command here must also be in [`command_names::COMMAND_NAMES`].
/// Tauri refuses to run one that is missing from that list.
pub fn run() -> tauri::Result<()> {
    #[cfg(feature = "smoke-test")]
    smoke_test::start_timer();

    tauri::Builder::default()
        // Neither adds a permission: the window can only use the commands below.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            #[cfg(feature = "smoke-test")]
            let folder = smoke_test::data_folder()?;
            #[cfg(not(feature = "smoke-test"))]
            let folder = app.path().app_data_dir()?;

            // A failure is shown in the window, because an app that closes
            // at once explains nothing.
            let started = tauri::async_runtime::block_on(async {
                Backend::open(&folder, backend::adapters).await
            })
            .map(Arc::new);
            if let Ok(backend) = &started {
                let window = app.handle();
                announce(window, backend.connections.changes(), SITES_CHANGED);
                announce(window, backend.backups.changes(), BACKUPS_CHANGED);
                announce(window, backend.backups.outcomes(), BACKUP_ENDED);
                announce(window, backend.uptime.changes(), UPTIME_CHANGED);
                announce(window, backend.health.changes(), HEALTH_CHANGED);
                announce(window, backend.cron.changes(), CRON_CHANGED);
                announce(window, backend.updates.changes(), UPDATE_RUNS_CHANGED);
                announce(window, backend.updates.outcomes(), AUTO_UPDATES_CHANGED);
                tauri::async_runtime::spawn(backend.uptime.clone().keep_checking());
                tauri::async_runtime::spawn(backend.clone().keep_to_the_schedule());
                tauri::async_runtime::spawn(backend.clone().keep_running_tasks());
            }
            let claude = started.as_ref().map_err(Clone::clone).and_then(|backend| {
                tauri::async_runtime::block_on(Claude::new(backend.clone())).map(Arc::new)
            });
            if let Ok(claude) = &claude {
                announce(app.handle(), claude.questions(), CLAUDE_ASKED);
                tauri::async_runtime::spawn(call_the_user(app.handle().clone(), claude.waiting()));
                let (claude, folder) = (claude.clone(), folder.clone());
                // Does nothing until the user switches the connection on.
                tauri::async_runtime::spawn(async move { claude.keep_answering(&folder).await });
            }
            app.manage(Updates::default());
            app.manage(ChosenFiles::default());
            app.manage(Started {
                backend: started,
                claude,
                folder,
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                let (app, paths) = (window.app_handle().clone(), paths.clone());
                // Looking at a file on a slow disk must not hold up the window.
                tauri::async_runtime::spawn_blocking(move || {
                    let files = app.state::<ChosenFiles>().add(paths);
                    let _ = app.emit(FILES_DROPPED, files);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::vault_status,
            commands::vault_unlock,
            commands::site_list,
            commands::site_add,
            commands::site_update,
            commands::site_connect,
            commands::site_pause,
            commands::site_remove,
            commands::profile_add,
            commands::profile_update,
            commands::profile_remove,
            commands::profile_test,
            commands::connection_log,
            commands::credential_set,
            commands::credential_set_up_key,
            commands::credential_import_key,
            commands::credential_delete,
            commands::profile_find_sites,
            commands::sftp_like_ssh,
            commands::host_key_offered,
            commands::host_key_accept,
            commands::identity_offered,
            commands::identity_accept,
            commands::agent_save_zip,
            commands::agent_install,
            commands::agent_check,
            commands::agent_confirm,
            commands::agent_about,
            commands::agent_update,
            commands::agent_remove,
            commands::operation_confirm,
            commands::operation_run,
            commands::operation_cancel,
            commands::file_download,
            commands::files_choose,
            commands::files_forget,
            commands::file_upload,
            commands::old_files_list,
            commands::software_list,
            commands::site_updates_start,
            commands::site_updates_list,
            commands::site_updates_wait,
            commands::site_updates_stop,
            commands::auto_updates_overview,
            commands::auto_updates_settings,
            commands::auto_updates_save,
            commands::auto_updates_save_site,
            commands::auto_updates_continue,
            commands::auto_updates_history,
            commands::uptime_list,
            commands::uptime_check,
            commands::uptime_check_change,
            commands::health_list,
            commands::health_check,
            commands::health_ignore,
            commands::cron_last,
            commands::cron_run,
            commands::cron_server_line,
            commands::cron_settings,
            commands::cron_settings_save,
            commands::backup_list,
            commands::backup_start,
            commands::backup_wait,
            commands::backup_overview,
            commands::backup_cancel,
            commands::backup_keep,
            commands::backup_delete,
            commands::backup_restore,
            commands::backup_restore_state,
            commands::backup_restore_stop,
            commands::backup_show,
            commands::backup_save_copy,
            commands::backup_open_file,
            commands::backup_settings,
            commands::backup_settings_save,
            commands::backup_settings_share,
            commands::backup_folder_choose,
            commands::backup_folder_reset,
            commands::recovery_code,
            commands::recovery_code_saved,
            commands::recovery_code_enter,
            commands::recovery_code_replace,
            commands::claude_status,
            commands::claude_save,
            commands::claude_decide,
            commands::claude_connect,
            commands::update_check,
            commands::update_install,
        ])
        .run(tauri::generate_context!())
}

/// The user is in the Claude app when Claude asks for a change.
async fn call_the_user(app: tauri::AppHandle, mut waiting: Receiver<()>) {
    while !matches!(waiting.recv().await, Err(RecvError::Closed)) {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.request_user_attention(Some(UserAttentionType::Critical));
        }
    }
}

fn announce<T: Clone + Send + 'static>(
    app: &tauri::AppHandle,
    mut changes: Receiver<T>,
    event: &'static str,
) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Missing some changes is fine, because the interface reads them all.
        while !matches!(changes.recv().await, Err(RecvError::Closed)) {
            let _ = app.emit(event, ());
        }
    });
}
