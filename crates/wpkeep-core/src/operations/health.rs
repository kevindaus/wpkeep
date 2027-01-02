//! The settings of a site that can make it unsafe or hide it.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::catalog::{NoInput, READ_LIMIT, READ_RETRY, short_text};
use crate::contracts::{CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate};

/// Reads settings and judges none of them. [`crate::health`] does that.
pub struct SiteHealth;

/// Nothing stands for a setting that couldn't be read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct SiteHealthOutput {
    /// Whether WordPress shows PHP's messages to visitors.
    pub errors_shown: Option<bool>,
    pub error_log: Option<ErrorLog>,
    pub registration: Option<Registration>,
    /// The address of the home page.
    pub home: Option<String>,
    /// Where WordPress itself is, which can be a folder below the home page.
    pub address: Option<String>,
    /// Whether the site asks search engines to stay away.
    pub hidden_from_search: Option<bool>,
}

/// Where WordPress writes PHP's messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ErrorLog {
    Off,
    /// `wp-content/debug.log`, which is on the website unless the server
    /// keeps visitors out.
    Usual,
    /// WPKeep doesn't ask where, because a path says much about a server.
    Elsewhere,
}

/// Whether visitors can make an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum Registration {
    Closed,
    Open {
        /// What new accounts may do, such as `subscriber`.
        role: String,
    },
}

impl Validate for SiteHealthOutput {
    fn validate(&self) -> Result<(), String> {
        for address in [&self.home, &self.address].into_iter().flatten() {
            short_text("address", address, 2000)?;
        }
        if let Some(Registration::Open { role }) = &self.registration {
            short_text("role", role, 255)?;
        }
        Ok(())
    }
}

impl Operation for SiteHealth {
    type Input = NoInput;
    type Output = SiteHealthOutput;

    const ID: OperationId = OperationId::from_static("site.health");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("site.health")]
    }
}
