//! The extension as one file, which the Claude app installs.

use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
    process::Command,
};

use serde_json::Value;
use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// The Claude app takes extensions on these systems only.
pub const CAN_CONNECT: bool = cfg!(any(target_os = "macos", windows));

/// `npm run build` makes these.
const MANIFEST: &[u8] = include_bytes!("../../../claude/dist/manifest.json");
const RELAY: &[u8] = include_bytes!("../../../claude/dist/relay.mjs");
const ICON: &[u8] = include_bytes!("../../../claude/dist/icon.png");

/// Has WPKeep's version, so that the Claude app replaces an older one.
pub fn package() -> Result<Vec<u8>> {
    let failed = |_| not_made();
    let mut manifest: Value = serde_json::from_slice(MANIFEST).map_err(|_| not_made())?;
    manifest["version"] = env!("CARGO_PKG_VERSION").into();
    let manifest = manifest.to_string();
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .unix_permissions(0o644);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("manifest.json", manifest.as_bytes()),
        ("relay.mjs", RELAY),
        ("icon.png", ICON),
    ] {
        zip.start_file(name, options).map_err(failed)?;
        zip.write_all(content).map_err(|_| not_made())?;
    }
    zip.finish().map(Cursor::into_inner).map_err(failed)
}

/// Opens the extension in the Claude app, which asks before it installs it.
pub async fn open_extension(folder: &Path) -> Result<()> {
    if !CAN_CONNECT {
        return Err(WpKeepError::harmless(
            ErrorCode::Unsupported,
            "The Claude app takes extensions on macOS and Windows only.",
        ));
    }
    let folder = folder.join("claude");
    let opening = tokio::task::spawn_blocking(move || {
        let file = folder.join("WPKeep.mcpb");
        let package = package()?;
        fs::create_dir_all(&folder)
            .and_then(|()| fs::write(&file, package))
            .map_err(|_| not_made())?;
        open(&file)
    });
    opening.await.map_err(|_| not_made())?
}

#[cfg(not(windows))]
fn open(file: &Path) -> Result<()> {
    // Names the app, so that no other one gets the file.
    let mut command = Command::new("/usr/bin/open");
    command.args(["-a", "Claude"]).arg(file);
    match command.output() {
        Ok(output) if output.status.success() => Ok(()),
        _ => Err(not_opened()),
    }
}

/// Windows has no way to name the app. Explorer's own answer says nothing.
#[cfg(windows)]
fn open(file: &Path) -> Result<()> {
    let opened = Command::new("explorer.exe").arg(file).spawn();
    opened.map(drop).map_err(|_| not_opened())
}

fn not_made() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "WPKeep couldn't make the extension for Claude.",
    )
}

fn not_opened() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::Unsupported,
        "WPKeep couldn't open the Claude app. Install it from claude.ai/download, open it once and try again.",
    )
}
