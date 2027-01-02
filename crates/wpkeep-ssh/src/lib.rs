//! Reaches a site over SSH. Nothing outside this crate uses the SSH library.

mod adapter;
mod agent;
mod backup;
mod changes;
mod command;
mod connection;
mod cron;
mod errors;
mod find;
mod health;
mod host_key;
mod keys;
mod login;
mod put_back;
mod restore;
mod run;
mod settings;
mod setup;
mod wordpress;

#[cfg(test)]
mod run_tests;

#[cfg(test)]
mod real_server_tests;

#[cfg(test)]
extern crate self as wpkeep_ssh;
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

pub use adapter::SshAdapter;
pub use agent::{check_agent_file, check_agent_folder};
pub use connection::SshConnection;
pub use find::{FoundFolder, find_sites};
pub use keys::unlock_key;
pub use settings::{Destination, SshSettings};
