//! Fails when the TypeScript types no longer match the Rust ones.
//! Run with `WPKEEP_UPDATE_TYPES=1` to write the current versions.

#![allow(clippy::unwrap_used)]

use std::{fs, path::Path};

use ts_rs::{Config, TS};
use wpkeep::commands::AppInfo;

fn check<T: TS + 'static>() {
    let config = Config::default();
    let expected = T::export_to_string(&config).unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ui/src/generated")
        .join(T::output_path().unwrap());

    if std::env::var_os("WPKEEP_UPDATE_TYPES").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &expected).unwrap();
    }

    let actual = fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert_eq!(
        actual,
        expected,
        "{} is out of date. Run WPKEEP_UPDATE_TYPES=1 cargo test -p wpkeep",
        path.display()
    );
}

#[test]
fn generated_types_are_current() {
    check::<AppInfo>();
}
