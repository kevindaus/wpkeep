//! Starts the desktop app and exposes a short list of commands to the interface.

pub mod command_names;
pub mod commands;
#[cfg(feature = "smoke-test")]
mod smoke_test;

/// Opens the main window and runs until the user quits.
///
/// Every command here must also be in [`command_names::COMMAND_NAMES`].
/// Tauri refuses to run one that is missing from that list.
pub fn run() -> tauri::Result<()> {
    #[cfg(feature = "smoke-test")]
    smoke_test::start_timer();

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![commands::app_info])
        .run(tauri::generate_context!())
}
