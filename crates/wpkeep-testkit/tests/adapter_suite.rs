//! The suite must accept a correct adapter and catch every broken one.
//! Without the second half, a suite that checked nothing would also pass.

use std::{collections::BTreeMap, sync::Arc};

use serde_json::json;
use wpkeep_core::contracts::{
    AdapterKind, ConnectionProfile, OperationId, ProfileId, ProfileState, SiteId,
};
use wpkeep_testkit::{
    AdapterUnderTest, Defect, FakeAdapter, FakeAuthentication, SECRET_MARKER, broken_adapter_rules,
};

const READ: OperationId = OperationId::from_static("plugins.list");

fn test_with(adapter: &FakeAdapter) -> AdapterUnderTest {
    let site_id = SiteId::random();
    let authentication = FakeAuthentication::default();
    let credential = authentication.add(site_id, adapter.password());
    let wrong_credential = authentication.add(site_id, format!("{SECRET_MARKER}-wrong"));
    AdapterUnderTest {
        adapter: Arc::new(adapter.clone()),
        profile: ConnectionProfile {
            id: ProfileId::random(),
            site_id,
            kind: AdapterKind::SSH,
            enabled: true,
            credential: Some(credential),
            settings: BTreeMap::new(),
            state: ProfileState::Unverified,
            last_error: None,
            last_checked_at: None,
        },
        authentication: Arc::new(authentication),
        wrong_credential,
        read: READ,
        input: json!({}),
    }
}

fn fake() -> FakeAdapter {
    FakeAdapter::new(AdapterKind::SSH, [(READ, json!({ "plugins": [] }))])
}

#[tokio::test(start_paused = true)]
async fn a_correct_adapter_breaks_no_rule() {
    let broken = broken_adapter_rules(&test_with(&fake())).await;
    assert_eq!(broken, Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn every_defect_is_caught() {
    let cases = [
        (Defect::LeaksSecretInError, "errors never contain a secret"),
        (Defect::IgnoresCancellation, "a run cancelled before"),
        (Defect::IgnoresDeadline, "a run past its deadline"),
        (
            Defect::AcceptsAnyCredential,
            "a wrong credential is rejected",
        ),
        (Defect::ClaimsUnknownOperation, "without a handler"),
        (Defect::SkipsProbedOperation, "a probe reports each"),
        (Defect::WorksAfterClose, "a closed session refuses"),
        (Defect::BlamesNetworkForBadPassword, "is not retried"),
        (Defect::IdentityChangesEachTime, "the same identity twice"),
    ];
    for (defect, rule) in cases {
        let adapter = fake();
        adapter.set_defect(defect);
        let broken = broken_adapter_rules(&test_with(&adapter)).await;
        assert!(
            broken.iter().any(|line| line.contains(rule)),
            "{defect:?} was not caught: {broken:?}"
        );
    }
}
