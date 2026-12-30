use std::{path::Path, process::Command};

use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};

/// Shows a file in the system's file manager. The path is always one that
/// WPKeep chose itself.
pub fn show_in_folder(file: &Path) -> Result<()> {
    command(file).spawn().map(drop).map_err(|error| {
        tracing::warn!(kind = ?error.kind(), "could not open the file manager");
        WpKeepError::harmless(
            ErrorCode::StorageFailed,
            format!(
                "WPKeep couldn't open the folder. The file is {}.",
                file.display()
            ),
        )
    })
}

#[cfg(target_os = "macos")]
fn command(file: &Path) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command.arg("-R").arg(file);
    command
}

#[cfg(windows)]
fn command(file: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new("explorer.exe");
    // Explorer has rules of its own for quotes. No file name can contain one.
    command.raw_arg(format!("/select,\"{}\"", file.display()));
    command
}

/// Linux has no common way to mark one file.
#[cfg(not(any(target_os = "macos", windows)))]
fn command(file: &Path) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(file.parent().unwrap_or(file));
    command
}
