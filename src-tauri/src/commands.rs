use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, Serialize, TS)]
#[ts(export_to = "AppInfo.ts")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
}

#[tauri::command]
pub fn app_info(app: tauri::AppHandle) -> AppInfo {
    #[cfg(feature = "smoke-test")]
    crate::smoke_test::succeed(&app);

    let package = app.package_info();
    AppInfo {
        name: "WPKeep".to_owned(),
        version: package.version.to_string(),
    }
}
