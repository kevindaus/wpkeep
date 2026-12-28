//! Lets an automated check prove that the window opens, the interface loads,
//! and the interface is allowed to call the core.

use std::{thread, time::Duration};

use tauri::AppHandle;

const LIMIT: Duration = Duration::from_secs(60);

pub fn start_timer() {
    thread::spawn(|| {
        thread::sleep(LIMIT);
        std::process::exit(1);
    });
}

pub fn succeed(app: &AppHandle) {
    app.exit(0);
}
