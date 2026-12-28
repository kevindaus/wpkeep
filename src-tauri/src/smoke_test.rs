//! Lets an automated check prove that the window opens, the interface loads,
//! and the interface is allowed to call the core.

use std::{io, path::PathBuf, thread, time::Duration};

use tauri::AppHandle;

const LIMIT: Duration = Duration::from_secs(if cfg!(feature = "update-test") {
    180
} else {
    60
});

pub fn start_timer() {
    thread::spawn(|| {
        thread::sleep(LIMIT);
        std::process::exit(1);
    });
}

/// An empty folder, so that the check never touches real data.
pub fn data_folder() -> io::Result<PathBuf> {
    Ok(tempfile::tempdir()?.keep())
}

#[cfg(not(feature = "update-test"))]
pub fn succeed(app: &AppHandle) {
    app.exit(0);
}

/// Installs the update on offer. The version that finds none is the newest,
/// and writes its number where `.github/test-update.sh` looks for it.
#[cfg(feature = "update-test")]
pub fn succeed(app: &AppHandle) {
    use tauri::Manager;

    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let updates = app.state::<crate::updates::Updates>();
            let result = match updates.check(&app).await {
                Ok(None) => format!("running {}", app.package_info().version),
                Ok(Some(_)) => match updates.install(&app, &app.state()).await {
                    Ok(()) => return,
                    Err(error) => format!("refused: {error}"),
                },
                Err(error) => format!("check failed: {error}"),
            };
            let file = std::env::temp_dir().join("wpkeep-update-test.txt");
            let _ = std::fs::write(file, result);
            app.exit(0);
        });
    });
}
