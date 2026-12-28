//! Keeps the list of commands, the handlers and the window's permissions in step.

#![allow(clippy::unwrap_used)]

use serde_json::Value;
use wpkeep::command_names::COMMAND_NAMES;

fn main_capability() -> Value {
    serde_json::from_str(include_str!("../capabilities/main.json")).unwrap()
}

#[test]
fn main_window_may_call_exactly_the_listed_commands() {
    let capability = main_capability();
    let mut allowed: Vec<_> = capability["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|permission| permission.as_str().unwrap().to_owned())
        .collect();
    let mut expected: Vec<_> = COMMAND_NAMES
        .iter()
        .map(|name| format!("allow-{}", name.replace('_', "-")))
        .collect();
    // The interface hears that something changed, but it cannot send events.
    expected.push("core:event:allow-listen".to_owned());
    expected.push("core:event:allow-unlisten".to_owned());
    allowed.sort();
    expected.sort();

    assert_eq!(allowed, expected);
}

#[test]
fn only_the_main_window_has_permissions() {
    let capability = main_capability();
    assert_eq!(capability["windows"], serde_json::json!(["main"]));
    assert!(
        capability.get("remote").is_none(),
        "no website may call the core"
    );

    let config: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    assert_eq!(
        config["app"]["security"]["capabilities"],
        serde_json::json!(["main"])
    );
}

#[test]
fn every_handler_is_a_listed_command() {
    let source = include_str!("../src/lib.rs");
    let start = source.find("generate_handler![").unwrap() + "generate_handler![".len();
    let end = start + source[start..].find(']').unwrap();
    let mut handlers: Vec<_> = source[start..end]
        .split(',')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| path.rsplit("::").next().unwrap())
        .collect();
    let mut listed = COMMAND_NAMES.to_vec();
    handlers.sort_unstable();
    listed.sort_unstable();

    assert_eq!(handlers, listed);
}
