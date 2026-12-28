use std::{sync::Arc, time::Duration};

use serde_json::Value;
use tokio::time::{Instant, timeout};
use wpkeep_core::contracts::{
    Adapter, AdapterSession, Authentication, CapabilityState, ConnectionProfile, CredentialRef,
    Effect, ErrorCategory, ErrorCode, OperationId, Result, RunContext, RunId, WpKeepError,
};

use crate::SECRET_MARKER;

const NOT_AN_OPERATION: OperationId = OperationId::from_static("suite.no_such_operation");
const PLENTY: Duration = Duration::from_secs(30);

/// What the suite needs in order to test an adapter. The passwords and keys
/// behind both credentials must contain [`SECRET_MARKER`] where possible.
pub struct AdapterUnderTest {
    pub adapter: Arc<dyn Adapter>,
    pub profile: ConnectionProfile,
    pub authentication: Arc<dyn Authentication>,
    /// Belongs to the same site, and the site must reject it.
    pub wrong_credential: CredentialRef,
    /// A read that the adapter handles, with input it accepts.
    pub read: OperationId,
    pub input: Value,
}

/// Checks the rules every adapter must follow, whatever protocol it speaks.
/// Returns one line for each broken rule.
pub async fn broken_adapter_rules(test: &AdapterUnderTest) -> Vec<String> {
    let mut suite = Suite {
        test,
        broken: Vec::new(),
    };
    suite.check_identity().await;
    suite.check_probe().await;
    suite.check_run().await;
    suite.check_limits().await;
    suite.check_close().await;
    suite.check_wrong_credential().await;
    suite.broken
}

struct Suite<'a> {
    test: &'a AdapterUnderTest,
    broken: Vec<String>,
}

fn context() -> RunContext {
    RunContext::new(RunId::random(), Instant::now() + PLENTY)
}

impl Suite<'_> {
    fn require(&mut self, holds: bool, rule: &str) {
        if !holds {
            self.broken.push(rule.to_owned());
        }
    }

    fn require_safe_text(&mut self, error: &WpKeepError) {
        self.require(
            !format!("{error:?}").contains(SECRET_MARKER),
            "errors never contain a secret",
        );
        self.require(
            !error.message.is_empty(),
            "every error has a message for the user",
        );
    }

    async fn open(&mut self) -> Option<Box<dyn AdapterSession>> {
        let opened = self
            .test
            .adapter
            .open(
                &self.test.profile,
                self.test.authentication.clone(),
                &context(),
            )
            .await;
        match opened {
            Ok(session) => Some(session),
            Err(error) => {
                self.broken
                    .push(format!("the right credential opens a session: {error:?}"));
                None
            }
        }
    }

    async fn run(&self, session: &dyn AdapterSession, context: &RunContext) -> Result<Value> {
        session
            .run(&self.test.read, self.test.input.clone(), context)
            .await
    }

    async fn check_identity(&mut self) {
        let Some(session) = self.open().await else {
            return;
        };
        let first = session.identify(&context()).await;
        let second = session.identify(&context()).await;
        self.require(first.is_ok(), "a session can identify the site");
        self.require(first == second, "the same site has the same identity twice");
        session.close().await;
    }

    async fn check_probe(&mut self) {
        let Some(session) = self.open().await else {
            return;
        };
        let asked = [self.test.read.clone(), NOT_AN_OPERATION];
        match session.probe(&asked, &context()).await {
            Err(error) => self.broken.push(format!("probing works: {error:?}")),
            Ok(reports) => {
                let names: Vec<_> = reports.iter().map(|r| r.capability.as_str()).collect();
                let expected: Vec<_> = asked.iter().map(OperationId::as_str).collect();
                self.require(
                    names == expected,
                    "a probe reports each operation asked about, once and in order",
                );
                let kind = self.test.adapter.kind();
                self.require(
                    reports.iter().all(|report| report.adapter == kind),
                    "reports carry the adapter's own kind",
                );
                self.require(
                    reports.iter().all(|report| {
                        report.capability.as_str() != NOT_AN_OPERATION.as_str()
                            || report.state == CapabilityState::Unsupported
                    }),
                    "an operation without a handler is unsupported",
                );
                self.require(
                    reports.iter().all(|report| {
                        report.state == CapabilityState::Supported || report.reason.is_some()
                    }),
                    "every state except supported has a reason",
                );
            }
        }
        session.close().await;
    }

    async fn check_run(&mut self) {
        self.require(
            self.test.adapter.handles().contains(&self.test.read),
            "the adapter lists the operation it is tested with",
        );
        let Some(session) = self.open().await else {
            return;
        };
        let result = self.run(session.as_ref(), &context()).await;
        self.require(result.is_ok(), "a supported read succeeds");

        match session
            .run(&NOT_AN_OPERATION, Value::Null, &context())
            .await
        {
            Ok(_) => self.require(false, "an operation without a handler is refused"),
            Err(error) => {
                self.require(
                    error.code == ErrorCode::Unsupported && error.effect == Effect::None,
                    "refusing an unknown operation reports UNSUPPORTED and no effect",
                );
                self.require_safe_text(&error);
            }
        }
        session.close().await;
    }

    async fn check_limits(&mut self) {
        let Some(session) = self.open().await else {
            return;
        };

        let cancelled = context();
        cancelled.cancel.cancel();
        let result = self.run(session.as_ref(), &cancelled).await;
        self.require(
            matches!(&result, Err(e) if e.code == ErrorCode::Cancelled && e.effect == Effect::None),
            "a run cancelled before it starts does nothing",
        );

        let late = RunContext::new(RunId::random(), Instant::now());
        let result = timeout(PLENTY, self.run(session.as_ref(), &late)).await;
        self.require(
            matches!(&result, Ok(Err(e)) if e.code.category() == ErrorCategory::Network && e.effect == Effect::None),
            "a run past its deadline does nothing",
        );
        session.close().await;
    }

    async fn check_close(&mut self) {
        let Some(session) = self.open().await else {
            return;
        };
        session.close().await;
        session.close().await;
        let result = self.run(session.as_ref(), &context()).await;
        self.require(
            matches!(&result, Err(e) if e.code == ErrorCode::ConnectionLost && e.effect == Effect::None),
            "a closed session refuses work",
        );
    }

    async fn check_wrong_credential(&mut self) {
        let mut profile = self.test.profile.clone();
        profile.credential = Some(self.test.wrong_credential);
        let result = self
            .test
            .adapter
            .open(&profile, self.test.authentication.clone(), &context())
            .await;
        match result {
            Ok(session) => {
                session.close().await;
                self.require(false, "a wrong credential is rejected");
            }
            Err(error) => {
                self.require(
                    error.code.category() == ErrorCategory::Authentication
                        && !error.may_try_again(true),
                    "a rejected credential is an authentication error and is not retried",
                );
                self.require(
                    error.effect == Effect::None,
                    "a rejected credential changes nothing",
                );
                self.require_safe_text(&error);
            }
        }
    }
}
