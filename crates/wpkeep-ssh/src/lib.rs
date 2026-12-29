//! Reaches a site over SSH. Nothing outside this crate uses the SSH library.

#[allow(dead_code, reason = "the WP-CLI handlers of the next milestone use it")]
mod command;
mod connection;
mod errors;
mod host_key;
mod keys;
mod login;
#[allow(dead_code, reason = "the WP-CLI handlers of the next milestone use it")]
mod run;
mod settings;

#[cfg(test)]
mod run_tests;

#[cfg(test)]
extern crate self as wpkeep_ssh;
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

pub use connection::SshConnection;
pub use keys::unlock_key;
pub use settings::SshSettings;
