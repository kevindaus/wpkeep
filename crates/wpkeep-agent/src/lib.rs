//! Reaches WordPress sites through the WPKeep Agent, a small PHP program that
//! runs on the site. Its code is in the `agent` folder of the repository.

mod adapter;
mod answer;
mod client;
mod errors;
mod problem;
#[cfg(test)]
mod real_server_tests;
mod settings;
mod signing;
#[cfg(test)]
mod support;

pub use adapter::AgentAdapter;
pub use client::{AgentAddress, AgentClient, Call};
