//! Fails when the extension no longer lists the tools that WPKeep has.
//! Run with `WPKEEP_UPDATE_TYPES=1` to write the current ones.
#![allow(clippy::unwrap_used)]

use std::{fs, path::Path};

use serde_json::Value;

#[test]
fn the_extension_lists_the_current_tools() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../claude/src/tools.json");
    let tools = wpkeep::claude::definitions();
    if std::env::var_os("WPKEEP_UPDATE_TYPES").is_some() {
        let text = serde_json::to_string_pretty(&tools).unwrap();
        fs::write(&path, text + "\n").unwrap();
    }
    let listed: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        listed, tools,
        "claude/src/tools.json is out of date. Run WPKEEP_UPDATE_TYPES=1 cargo test -p wpkeep"
    );
}
