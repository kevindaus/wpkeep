//! Starts the desktop app and exposes a short list of commands to the interface.

pub mod backend;
pub mod command_names;
pub mod commands;
#[cfg(feature = "smoke-test")]
mod smoke_test;
pub mod updates;
pub mod views;

use std::sync::Arc;

use tauri::{Emitter, Manager};
use tokio::sync::broadcast::error::RecvError;

use backend::Backend;
use commands::Started;
use updates::Updates;

#[cfg(all(feature = "fake-adapters", not(debug_assertions)))]
compile_error!("fake adapters must never be part of a release build");

/// Tells the interface to read the list of sites again.
const SITES_CHANGED: &str = "sites-changed";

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
                announce_changes(app.handle().clone(), backend);
            }
            app.manage(Updates::default());
            app.manage(Started {
                backend: started,
                folder,
            });
            Ok(())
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
            commands::host_key_offered,
            commands::host_key_accept,
            commands::identity_offered,
            commands::identity_accept,
            commands::operation_confirm,
            commands::operation_run,
            commands::operation_cancel,
            commands::software_list,
            commands::update_check,
            commands::update_install,
        ])
        .run(tauri::generate_context!())
}

fn announce_changes(app: tauri::AppHandle, backend: &Arc<Backend>) {
    let mut changes = backend.connections.changes();
    tauri::async_runtime::spawn(async move {
        // Missing some changes is fine, because the interface reads them all.
        while !matches!(changes.recv().await, Err(RecvError::Closed)) {
            let _ = app.emit(SITES_CHANGED, ());
        }
    });
}
