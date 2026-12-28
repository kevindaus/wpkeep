use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use serde_json::Value;
use tokio::time::Instant;
use uuid::Uuid;

use crate::contracts::{ConfirmationToken, OperationId, SiteId};

const VALID_FOR: Duration = Duration::from_secs(5 * 60);

struct Agreed {
    site: SiteId,
    operation: OperationId,
    input: Value,
    until: Instant,
}

/// What the user agreed to and has not used yet.
#[derive(Default)]
pub(super) struct Confirmations {
    agreed: Mutex<HashMap<String, Agreed>>,
}

impl Confirmations {
    pub fn issue(&self, site: SiteId, operation: OperationId, input: Value) -> ConfirmationToken {
        // A version 4 UUID comes from the system's secure random source.
        let token = Uuid::new_v4().to_string();
        let now = Instant::now();
        let mut agreed = self.agreed.lock().unwrap_or_else(PoisonError::into_inner);
        agreed.retain(|_, other| other.until > now);
        agreed.insert(
            token.clone(),
            Agreed {
                site,
                operation,
                input,
                until: now + VALID_FOR,
            },
        );
        ConfirmationToken(token)
    }

    /// Uses up the token. It works once, and only for what the user saw.
    pub fn redeem(
        &self,
        token: &ConfirmationToken,
        site: SiteId,
        operation: &OperationId,
        input: &Value,
    ) -> bool {
        self.agreed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&token.0)
            .is_some_and(|agreed| {
                agreed.until > Instant::now()
                    && agreed.site == site
                    && agreed.operation == *operation
                    && agreed.input == *input
            })
    }
}
