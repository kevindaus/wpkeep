//! Fakes and shared test suites. Only other crates' tests may use this crate.

mod adapter_suite;
mod fake_adapter;
mod fake_authentication;
mod fake_history;
mod fake_store;
mod fake_vault;

pub use adapter_suite::*;
pub use fake_adapter::*;
pub use fake_authentication::*;
pub use fake_history::*;
pub use fake_store::*;
pub use fake_vault::*;

/// Part of every fake secret. Tests search logs, errors and files for it, and
/// finding it anywhere means that a secret leaked.
pub const SECRET_MARKER: &str = "wpkeep-fake-secret";
