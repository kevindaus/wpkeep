use std::{fmt, time::Duration};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{CapabilityId, OperationId};

/// How much harm an operation could do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Read,
    /// Changes nothing, but exports private data.
    Sensitive,
    Change,
    Destructive,
}

impl Risk {
    /// Whether the operation can alter the site.
    #[must_use]
    pub const fn changes_site(self) -> bool {
        matches!(self, Self::Change | Self::Destructive)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Includes the first attempt.
    pub max_attempts: u32,
    /// Whether running it twice has the same result as running it once.
    pub safe_to_repeat: bool,
}

/// A check that the type alone cannot express, such as a length limit.
/// The message is shown to the user.
pub trait Validate {
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// One thing WPKeep can do to a site. It says what the operation means, and
/// not how any adapter performs it.
pub trait Operation: Send + Sync + 'static {
    type Input: Serialize + DeserializeOwned + Validate + Send;
    type Output: Serialize + DeserializeOwned + Validate + Send;

    const ID: OperationId;
    const VERSION: u32;
    const RISK: Risk;
    const TIMEOUT: Duration;
    const RETRY: RetryPolicy;
    /// A read that shows what really happened when the outcome is unknown.
    const RECONCILE: Option<OperationId> = None;
    /// Whether a refusal is only about the file that was asked for. The next
    /// one can still work, so WPKeep must not stop asking.
    const REFUSED_ONE_BY_ONE: bool = false;
    /// Whether it ends by itself when it is cancelled or out of time. It then
    /// cleans up, and knows whether it had begun to change the site.
    const STOPS_ITSELF: bool = false;
    /// For a transfer that can take hours. It waits for a change that runs,
    /// and then nothing waits for it.
    const LETS_OTHERS_PASS: bool = false;

    fn requires() -> Vec<CapabilityId>;
}

type Check = fn(&Value) -> Result<(), String>;

/// An [`Operation`] in the form the registry stores.
#[derive(Clone)]
pub struct OperationDefinition {
    pub id: OperationId,
    pub version: u32,
    pub risk: Risk,
    pub timeout: Duration,
    pub retry: RetryPolicy,
    pub reconcile: Option<OperationId>,
    pub requires: Vec<CapabilityId>,
    pub refused_one_by_one: bool,
    pub stops_itself: bool,
    pub lets_others_pass: bool,
    check_input: Check,
    check_output: Check,
}

impl OperationDefinition {
    #[must_use]
    pub fn of<O: Operation>() -> Self {
        Self {
            id: O::ID,
            version: O::VERSION,
            risk: O::RISK,
            timeout: O::TIMEOUT,
            retry: O::RETRY,
            reconcile: O::RECONCILE,
            requires: O::requires(),
            refused_one_by_one: O::REFUSED_ONE_BY_ONE,
            stops_itself: O::STOPS_ITSELF,
            lets_others_pass: O::LETS_OTHERS_PASS,
            check_input: check::<O::Input>,
            check_output: check::<O::Output>,
        }
    }

    pub fn check_input(&self, input: &Value) -> Result<(), String> {
        (self.check_input)(input)
    }

    /// Sites are not trusted, so what they return is checked as well.
    pub fn check_output(&self, output: &Value) -> Result<(), String> {
        (self.check_output)(output)
    }
}

impl fmt::Debug for OperationDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OperationDefinition")
            .field("id", &self.id)
            .field("version", &self.version)
            .field("risk", &self.risk)
            .finish_non_exhaustive()
    }
}

fn check<T: DeserializeOwned + Validate>(value: &Value) -> Result<(), String> {
    T::deserialize(value)
        .map_err(|error| error.to_string())?
        .validate()
}
