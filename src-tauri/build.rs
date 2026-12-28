include!("src/command_names.rs");

fn main() {
    // Listing the commands makes Tauri refuse any that no capability allows.
    // Without this list, every command is open to every window.
    let manifest = tauri_build::AppManifest::new().commands(COMMAND_NAMES);
    if let Err(error) =
        tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
    {
        panic!("could not prepare the Tauri build: {error:#}");
    }
}
