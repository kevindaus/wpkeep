use std::sync::Arc;

use async_trait::async_trait;
use tokio::time::Instant;

use super::dispatcher::Dispatcher;
use crate::{
    connections::Session,
    contracts::{
        CapabilityReport, CapabilityService, CapabilitySet, CapabilityState, Effect,
        OperationDefinition, OperationId, Result, RunContext, RunId, SiteId, WpKeepError,
    },
};

const PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Asks a connection what it can do, and remembers the answer with it.
pub(super) async fn probe(
    session: &Session,
    operations: &[OperationId],
    context: &RunContext,
) -> Result<()> {
    let reports = context
        .limit(Effect::None, session.probe(operations, context))
        .await?;
    session.with_capabilities(|known| {
        for report in reports {
            known.record(report);
        }
    });
    Ok(())
}

/// The worst state among everything the operation needs, with its reason.
pub(super) fn readiness(
    session: &Session,
    definition: &OperationDefinition,
) -> (CapabilityState, Option<String>) {
    session.with_capabilities(|known| {
        definition
            .requires
            .iter()
            .map(|needed| {
                let report: Option<&CapabilityReport> = known.reports_for(needed).next();
                report.map_or((CapabilityState::Unverified, None), |report| {
                    (report.state, report.reason.clone())
                })
            })
            .max_by_key(|(state, _)| state.rank())
            .unwrap_or((CapabilityState::Supported, None))
    })
}

#[async_trait]
impl CapabilityService for Dispatcher {
    fn get(&self, site: SiteId) -> CapabilitySet {
        let mut merged = CapabilitySet::default();
        for session in self.connections.open_sessions(site) {
            session.with_capabilities(|known| {
                for capability in known.capabilities() {
                    for report in known.reports_for(capability) {
                        merged.record(report.clone());
                    }
                }
            });
        }
        merged
    }

    async fn refresh(&self, site: SiteId) -> Result<CapabilitySet> {
        let operations: Vec<_> = self.registry.ids().cloned().collect();
        let mut failure: Option<WpKeepError> = None;
        for profile in self.connections.site(site)?.profiles {
            if !profile.enabled {
                continue;
            }
            let context = RunContext::new(RunId::random(), Instant::now() + PROBE_LIMIT);
            let result = async {
                let session: Arc<Session> = self.connections.session(profile.id, None).await?;
                let probed = probe(&session, &operations, &context).await;
                if let Err(error) = &probed {
                    self.connections
                        .report_failure(profile.id, &session, error)
                        .await;
                }
                probed
            }
            .await;
            if let Err(error) = result {
                failure.get_or_insert(error);
            }
        }
        failure.map_or_else(|| Ok(self.get(site)), Err)
    }

    fn invalidate(&self, site: SiteId) {
        for session in self.connections.open_sessions(site) {
            session.with_capabilities(|known| *known = CapabilitySet::default());
        }
    }
}
