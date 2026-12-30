//! Reaches WordPress sites through the WPKeep Agent, a small PHP program that
//! runs on the site. Its code is in the `agent` folder of the repository.

mod adapter;
mod answer;
mod bundle;
mod client;
mod errors;
mod pairing;
mod problem;
#[cfg(test)]
mod real_server_tests;
mod release;
mod settings;
mod signing;
mod site_agents;
#[cfg(test)]
mod support;
mod update;

pub use adapter::AgentAdapter;
pub use bundle::{NewAgent, NewKey, agent_zip, new_agent, new_key};
pub use client::{AgentAddress, AgentClient, AgentPlace, Call};
pub use pairing::PairedSite;
pub use release::{AgentRelease, PURPOSE as RELEASE_PURPOSE, release_list};
pub use site_agents::{AgentAbout, FoundSite, Removal, SiteAgents};
