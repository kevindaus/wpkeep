//! Keeps the core crate free of protocol, storage and interface dependencies.

/// Every crate the core may use. Adding one is an architectural decision.
const ALLOWED: &[&str] = &[
    "async-trait",
    "serde",
    "serde_json",
    "thiserror",
    "time",
    "tokio",
    "tokio-util",
    "tracing",
    // Optional, and only for describing types to the interface.
    "ts-rs",
    "url",
    "uuid",
    "zeroize",
];

#[test]
fn core_depends_only_on_allowed_crates() {
    let manifest = include_str!("../Cargo.toml");
    let mut in_dependencies = false;
    let mut unexpected = Vec::new();

    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_dependencies = line == "[dependencies]";
            assert!(
                !line.starts_with("[dependencies.") && !line.starts_with("[target."),
                "declare core dependencies under [dependencies] so this test can see them"
            );
            continue;
        }
        if !in_dependencies || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let name = line.split(['=', '.', ' ']).next().unwrap_or_default();
        if !ALLOWED.contains(&name) {
            unexpected.push(name);
        }
    }

    assert!(
        unexpected.is_empty(),
        "wpkeep-core may not depend on {unexpected:?}"
    );
}
