//! Every step of the connection lifecycle, with fake adapters and a simulated
//! clock.
#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use tokio::time::{Instant, sleep, timeout};
use wpkeep_core::{
    connections::{ConnectionManager, LogKind, Services, SiteDetails},
    contracts::{
        AdapterKind, Authentication, ConnectionStatus, CredentialKind, Environment, ErrorCode,
        IdentityStrength, InstallationIdentity, OperationId, ProfileId, ProfileState, Purpose,
        RunContext, RunId, SecretBytes, SiteId, UserAction, WpKeepError,
    },
};
use wpkeep_testkit::{FakeAdapter, FakeAuthentication, FakeStore};

const LIST: OperationId = OperationId::from_static("plugins.list");

struct World {
    store: Arc<FakeStore>,
    credentials: Arc<FakeAuthentication>,
    ssh: FakeAdapter,
    agent: FakeAdapter,
}

impl World {
    fn new() -> Self {
        let adapter = |kind| FakeAdapter::new(kind, [(LIST, serde_json::json!([]))]);
        Self {
            store: Arc::default(),
            credentials: Arc::default(),
            ssh: adapter(AdapterKind::SSH),
            agent: adapter(AdapterKind::AGENT),
        }
    }

    /// Calling it again imitates a restart of the app.
    async fn manager(&self) -> ConnectionManager {
        ConnectionManager::load(Services {
            store: self.store.clone(),
            credentials: self.credentials.clone(),
            authentication: self.credentials.clone(),
            adapters: vec![Arc::new(self.ssh.clone()), Arc::new(self.agent.clone())],
        })
        .await
        .unwrap()
    }
}

fn details(name: &str) -> SiteDetails {
    SiteDetails {
        name: name.to_owned(),
        url: "https://example.com".to_owned(),
        environment: Environment::Production,
        linked_site: None,
        category: None,
        tags: Vec::new(),
    }
}

async fn add(manager: &ConnectionManager, site: SiteId, adapter: &FakeAdapter) -> ProfileId {
    use wpkeep_core::contracts::Adapter;
    let profile = manager
        .add_profile(site, adapter.kind(), BTreeMap::new())
        .await
        .unwrap();
    save_password(manager, profile.id, &adapter.password()).await;
    profile.id
}

async fn save_password(manager: &ConnectionManager, profile: ProfileId, password: &str) {
    manager
        .set_credential(
            profile,
            CredentialKind::Password,
            SecretBytes::new(password.as_bytes().to_vec()),
        )
        .await
        .unwrap();
}

/// Waits for a status, for at most an hour of simulated time.
async fn reach(manager: &ConnectionManager, site: SiteId, wanted: ConnectionStatus) {
    let mut changes = manager.changes();
    let reached = timeout(Duration::from_secs(3600), async {
        while status(manager, site) != wanted {
            changes.recv().await.unwrap();
        }
    });
    assert!(
        reached.await.is_ok(),
        "wanted {wanted:?}, stayed {:?}",
        status(manager, site)
    );
}

fn status(manager: &ConnectionManager, site: SiteId) -> ConnectionStatus {
    manager.site(site).unwrap().status
}

fn lost() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::ConnectionLost, "Lost.")
}

fn rejected() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::AuthRejected, "Rejected.")
}

fn other_installation() -> InstallationIdentity {
    InstallationIdentity {
        home_url: "https://other.example.com".to_owned(),
        database_hash: None,
        agent_id: None,
        strength: IdentityStrength::Verified,
    }
}

#[tokio::test(start_paused = true)]
async fn registered_then_testing_then_ready() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    assert_eq!(status(&manager, site), ConnectionStatus::Registered);

    add(&manager, site, &world.ssh).await;
    assert_eq!(status(&manager, site), ConnectionStatus::Testing);
    reach(&manager, site, ConnectionStatus::Ready).await;

    let snapshot = manager.site(site).unwrap();
    assert!(snapshot.site.identity.is_some());
    assert_eq!(snapshot.profiles[0].state, ProfileState::Ok);
    assert!(snapshot.profiles[0].last_checked_at.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_rejected_login_is_tried_once_until_the_user_fixes_it() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let profile = manager
        .add_profile(site, AdapterKind::SSH, BTreeMap::new())
        .await
        .unwrap()
        .id;
    save_password(&manager, profile, "wrong").await;
    reach(&manager, site, ConnectionStatus::ActionNeeded).await;

    sleep(Duration::from_secs(24 * 3600)).await;
    let error = manager.session(profile, None).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::AuthRejected);
    assert_eq!(world.ssh.opens(), 1);

    save_password(&manager, profile, &world.ssh.password()).await;
    assert_eq!(status(&manager, site), ConnectionStatus::Testing);
    reach(&manager, site, ConnectionStatus::Ready).await;
    assert_eq!(world.credentials.count(site), 1);
}

#[tokio::test(start_paused = true)]
async fn a_network_failure_is_retried_five_times_then_checked_every_five_minutes() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    for _ in 0..7 {
        world.ssh.fail_next_open(lost());
    }
    add(&manager, site, &world.ssh).await;

    let mut waits = Vec::new();
    let mut last = Instant::now();
    for attempt in 1..=8 {
        while world.ssh.opens() < attempt {
            sleep(Duration::from_millis(10)).await;
        }
        waits.push(last.elapsed().as_secs_f64());
        last = Instant::now();
        sleep(Duration::from_millis(20)).await;
        let expected = match attempt {
            1..=5 => ConnectionStatus::Testing,
            6..=7 => ConnectionStatus::Offline,
            _ => ConnectionStatus::Ready,
        };
        assert_eq!(status(&manager, site), expected, "after attempt {attempt}");
    }
    for (wait, planned) in waits[1..]
        .iter()
        .zip([1.0, 2.0, 4.0, 8.0, 16.0, 300.0, 300.0])
    {
        assert!(
            (planned..planned * 1.2 + 0.1).contains(wait),
            "waited {wait} instead of {planned}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn one_failing_adapter_degrades_the_site_until_it_recovers() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    add(&manager, site, &world.agent).await;
    reach(&manager, site, ConnectionStatus::Ready).await;
    let session = manager.session(ssh, None).await.unwrap();

    for _ in 0..6 {
        world.ssh.fail_next_open(lost());
    }
    manager.report_failure(ssh, &session, &lost()).await;
    assert_eq!(status(&manager, site), ConnectionStatus::Degraded);
    sleep(Duration::from_secs(60)).await;
    assert_eq!(status(&manager, site), ConnectionStatus::Degraded);

    reach(&manager, site, ConnectionStatus::Ready).await;
    assert_eq!(world.agent.opens(), 1, "the working adapter is left alone");
}

#[tokio::test(start_paused = true)]
async fn a_degraded_site_goes_offline_when_nothing_is_reachable() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    let agent = add(&manager, site, &world.agent).await;
    reach(&manager, site, ConnectionStatus::Ready).await;

    for (profile, adapter) in [(ssh, &world.ssh), (agent, &world.agent)] {
        adapter.set_open_delay(Duration::from_secs(1));
        let session = manager.session(profile, None).await.unwrap();
        for _ in 0..6 {
            adapter.fail_next_open(lost());
        }
        manager.report_failure(profile, &session, &lost()).await;
        if profile == ssh {
            assert_eq!(status(&manager, site), ConnectionStatus::Degraded);
        }
    }
    reach(&manager, site, ConnectionStatus::Offline).await;
    reach(&manager, site, ConnectionStatus::Testing).await;
    reach(&manager, site, ConnectionStatus::Ready).await;
}

#[tokio::test(start_paused = true)]
async fn a_login_rejected_during_use_needs_the_user() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    let session = manager.session(ssh, None).await.unwrap();
    manager.report_failure(ssh, &session, &rejected()).await;
    assert_eq!(status(&manager, site), ConnectionStatus::ActionNeeded);
    sleep(Duration::from_secs(3600)).await;
    assert_eq!(world.ssh.opens(), 1);
}

#[tokio::test(start_paused = true)]
async fn late_or_unrelated_errors_do_not_disturb_a_working_connection() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    let old = manager.session(ssh, None).await.unwrap();
    let unrelated = WpKeepError::harmless(ErrorCode::WordpressError, "Failed.");
    manager.report_failure(ssh, &old, &unrelated).await;
    assert_eq!(status(&manager, site), ConnectionStatus::Ready);

    manager.test_profile(ssh).await.unwrap();
    manager.report_failure(ssh, &old, &lost()).await;
    assert_eq!(status(&manager, site), ConnectionStatus::Ready);
    assert_eq!(world.ssh.opens(), 2);
}

#[tokio::test(start_paused = true)]
async fn another_installation_is_refused() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    add(&manager, site, &world.ssh).await;
    reach(&manager, site, ConnectionStatus::Ready).await;
    let registered = manager.site(site).unwrap().site.identity;

    world.agent.set_identity(other_installation());
    let agent = add(&manager, site, &world.agent).await;
    let error = manager.session(agent, None).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::IdentityMismatch);
    assert_eq!(status(&manager, site), ConnectionStatus::Degraded);
    assert_eq!(manager.site(site).unwrap().site.identity, registered);
}

#[tokio::test(start_paused = true)]
async fn what_a_connection_finds_is_saved_once_it_works() {
    let world = World::new();
    let manager = world.manager().await;
    let found = BTreeMap::from([("path".to_owned(), "/srv/www".to_owned())]);
    world.ssh.set_found_settings(found.clone());
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    reach(&manager, site, ConnectionStatus::Ready).await;
    assert_eq!(manager.profile(ssh).unwrap().settings, found);
    assert_eq!(world.ssh.opens(), 1);
    let restarted = world.manager().await;
    assert_eq!(restarted.profile(ssh).unwrap().settings, found);

    // A folder that leads to another site isn't kept.
    let other = manager.add_site(details("B")).await.unwrap().id;
    add(&manager, other, &world.agent).await;
    reach(&manager, other, ConnectionStatus::Ready).await;
    world.ssh.set_identity(other_installation());
    let ssh = add(&manager, other, &world.ssh).await;
    let error = manager.session(ssh, None).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::IdentityMismatch);
    assert!(manager.profile(ssh).unwrap().settings.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_old_connection_is_checked_again_before_use() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    let minute = Some(Duration::from_secs(60));
    manager.session(ssh, minute).await.unwrap();

    world.ssh.set_identity(other_installation());
    manager.session(ssh, minute).await.unwrap();
    sleep(Duration::from_secs(61)).await;
    let error = manager.session(ssh, minute).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::IdentityMismatch);
    assert_eq!(error.action, Some(UserAction::ConfirmIdentity));
    assert_eq!(status(&manager, site), ConnectionStatus::ActionNeeded);
}

#[tokio::test(start_paused = true)]
async fn callers_at_the_same_time_share_one_attempt() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    let (a, b, c) = tokio::join!(
        manager.session(ssh, None),
        manager.session(ssh, None),
        manager.session(ssh, None)
    );
    assert!(Arc::ptr_eq(&a.unwrap(), &b.unwrap()));
    assert!(c.is_ok());
    assert_eq!(world.ssh.opens(), 1);
}

#[tokio::test(start_paused = true)]
async fn using_an_offline_site_tries_at_once() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    for _ in 0..6 {
        world.ssh.fail_next_open(lost());
    }
    let ssh = add(&manager, site, &world.ssh).await;
    reach(&manager, site, ConnectionStatus::Offline).await;

    let started = Instant::now();
    assert!(manager.session(ssh, None).await.is_ok());
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test(start_paused = true)]
async fn a_paused_site_is_left_alone_and_running_work_can_finish() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    let session = manager.session(ssh, None).await.unwrap();

    manager.set_paused(site, true).await.unwrap();
    assert_eq!(status(&manager, site), ConnectionStatus::Paused);
    let context = RunContext::new(RunId::random(), Instant::now() + Duration::from_secs(5));
    assert!(
        session
            .run(&LIST, serde_json::Value::Null, &context)
            .await
            .is_ok()
    );
    let error = manager.session(ssh, None).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::PolicyBlocked);

    let restarted = world.manager().await;
    restarted.connect(site);
    sleep(Duration::from_secs(3600)).await;
    assert_eq!(status(&restarted, site), ConnectionStatus::Paused);
    assert_eq!(world.ssh.opens(), 1);

    manager.set_paused(site, false).await.unwrap();
    reach(&manager, site, ConnectionStatus::Ready).await;
}

#[tokio::test(start_paused = true)]
async fn pausing_stops_the_retries() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    world.ssh.fail_next_open(lost());
    add(&manager, site, &world.ssh).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(world.ssh.opens(), 1);
    manager.set_paused(site, true).await.unwrap();
    sleep(Duration::from_secs(3600)).await;
    assert_eq!(world.ssh.opens(), 1);
}

#[tokio::test(start_paused = true)]
async fn only_opening_a_site_connects_it_and_never_repeats_a_rejected_login() {
    let world = World::new();
    let (good, bad) = {
        let manager = world.manager().await;
        let good = manager.add_site(details("Good")).await.unwrap().id;
        add(&manager, good, &world.ssh).await;
        reach(&manager, good, ConnectionStatus::Ready).await;
        let bad = manager.add_site(details("Bad")).await.unwrap().id;
        let profile = manager
            .add_profile(bad, AdapterKind::AGENT, BTreeMap::new())
            .await
            .unwrap();
        save_password(&manager, profile.id, "wrong").await;
        reach(&manager, bad, ConnectionStatus::ActionNeeded).await;
        (good, bad)
    };

    let manager = world.manager().await;
    assert_eq!(status(&manager, good), ConnectionStatus::Registered);
    // Starting WPKeep logs in nowhere.
    let before = world.ssh.opens();
    sleep(Duration::from_secs(3600)).await;
    assert_eq!(world.ssh.opens(), before);
    assert_eq!(status(&manager, good), ConnectionStatus::Registered);

    manager.connect(good);
    manager.connect(bad);
    reach(&manager, good, ConnectionStatus::Ready).await;
    sleep(Duration::from_secs(3600)).await;
    // Opening a site that works already doesn't log in again.
    manager.connect(good);
    sleep(Duration::from_secs(1)).await;
    assert_eq!(world.ssh.opens(), before + 1);
    assert_eq!(status(&manager, bad), ConnectionStatus::ActionNeeded);
    assert_eq!(world.agent.opens(), 1);
}

#[tokio::test(start_paused = true)]
async fn unlocking_the_vault_reconnects_only_what_waited_for_it() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    world
        .ssh
        .fail_next_open(WpKeepError::harmless(ErrorCode::VaultLocked, "Locked."));
    world.agent.fail_next_open(rejected());
    add(&manager, site, &world.ssh).await;
    add(&manager, site, &world.agent).await;
    reach(&manager, site, ConnectionStatus::ActionNeeded).await;

    manager.vault_unlocked();
    reach(&manager, site, ConnectionStatus::Degraded).await;
    assert_eq!((world.ssh.opens(), world.agent.opens()), (2, 1));
}

#[tokio::test(start_paused = true)]
async fn removing_a_site_leaves_no_trace_and_does_not_touch_others() {
    let world = World::new();
    let manager = world.manager().await;
    let a = manager.add_site(details("A")).await.unwrap().id;
    let b = manager
        .add_site(SiteDetails {
            linked_site: Some(a),
            category: None,
            tags: Vec::new(),
            ..details("B")
        })
        .await
        .unwrap()
        .id;
    add(&manager, a, &world.ssh).await;
    let other = add(&manager, b, &world.ssh).await;
    reach(&manager, a, ConnectionStatus::Ready).await;

    manager.remove_site(a).await.unwrap();
    assert!(manager.site(a).is_err());
    assert_eq!(world.credentials.count(a), 0);
    assert_eq!(manager.site(b).unwrap().site.linked_site, None);
    assert!(manager.session(other, None).await.is_ok());
    assert_eq!(world.manager().await.sites().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_change_that_cannot_be_saved_does_not_happen() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("Before")).await.unwrap().id;
    let profile = manager
        .add_profile(site, AdapterKind::SSH, BTreeMap::new())
        .await
        .unwrap()
        .id;
    world.store.set_broken(true);

    assert!(manager.add_site(details("New")).await.is_err());
    assert!(manager.update_site(site, details("After")).await.is_err());
    assert!(manager.set_paused(site, true).await.is_err());
    let secret = SecretBytes::new(b"secret".to_vec());
    let saved = manager
        .set_credential(profile, CredentialKind::Password, secret)
        .await;
    assert!(saved.is_err());

    assert_eq!(manager.sites().len(), 1);
    let snapshot = manager.site(site).unwrap();
    assert_eq!(snapshot.site.name, "Before");
    assert!(!snapshot.site.paused);
    assert_eq!(world.credentials.count(site), 0, "no secret is left behind");
}

#[tokio::test]
async fn a_site_that_becomes_production_gets_its_protection() {
    let manager = World::new().manager().await;
    let staging = SiteDetails {
        environment: Environment::Staging,
        ..details("A")
    };
    let site = manager.add_site(staging).await.unwrap();
    assert!(!site.policy.confirm_every_change);
    let site = manager.update_site(site.id, details("A")).await.unwrap();
    assert!(site.policy.confirm_every_change);
}

#[tokio::test]
async fn a_category_keeps_the_spelling_of_other_sites() {
    let manager = World::new().manager().await;
    let named = |name: &str, category: &str| SiteDetails {
        category: Some(category.to_owned()),
        tags: vec!["Live".to_owned()],
        ..details(name)
    };
    let a = manager.add_site(named("A", "RunCloud")).await.unwrap();
    assert_eq!(a.tags, ["live"]);
    let b = manager.add_site(named("B", "runcloud")).await.unwrap();
    assert_eq!(b.category.as_deref(), Some("RunCloud"));

    // The only site in a category can change its spelling.
    manager.update_site(b.id, details("B")).await.unwrap();
    let a = manager.update_site(a.id, named("A", "Runcloud")).await;
    assert_eq!(a.unwrap().category.as_deref(), Some("Runcloud"));
}

#[tokio::test]
async fn unusable_details_are_refused() {
    let manager = World::new().manager().await;
    for url in [
        "example.com",
        "ftp://example.com",
        "javascript:alert(1)",
        "https://user:pass@example.com",
        "https://example.com/?a=b",
        "https://",
    ] {
        let details = SiteDetails {
            url: url.to_owned(),
            ..details("A")
        };
        let error = manager.add_site(details).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput, "{url}");
    }
    assert!(manager.add_site(details("  ")).await.is_err());

    let site = manager.add_site(details("A")).await.unwrap().id;
    let kinds = [AdapterKind::SSH, AdapterKind::SSH, AdapterKind::SFTP];
    let mut results = Vec::new();
    for kind in kinds {
        let added = manager.add_profile(site, kind, BTreeMap::new()).await;
        results.push(added.err().map(|error| error.code));
    }
    assert_eq!(
        results,
        [
            None,
            Some(ErrorCode::InvalidInput),
            Some(ErrorCode::NoAdapter)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_server_that_never_answers_counts_as_a_network_failure() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    world.ssh.set_open_delay(Duration::from_secs(3600));
    let ssh = add(&manager, site, &world.ssh).await;
    let started = Instant::now();
    let error = manager.test_profile(ssh).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::ConnectTimeout);
    assert_eq!(started.elapsed().as_secs(), 15);
}

#[tokio::test(start_paused = true)]
async fn the_user_can_accept_the_site_that_was_shown() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    let agent = add(&manager, site, &world.agent).await;
    reach(&manager, site, ConnectionStatus::Ready).await;
    assert_eq!(manager.other_site(ssh), None);

    world.ssh.set_identity(other_installation());
    manager.test_profile(ssh).await.unwrap_err();
    let shown = manager.other_site(ssh).unwrap();
    assert_eq!(shown.known.home_url, "https://example.com");
    assert_eq!(shown.found, other_installation());

    // Another site answers before the user decides.
    let third = InstallationIdentity {
        home_url: "https://third.example.com".to_owned(),
        ..other_installation()
    };
    world.ssh.set_identity(third.clone());
    manager.test_profile(ssh).await.unwrap_err();
    let error = manager
        .accept_other_site(ssh, shown.finding)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidInput);

    let shown = manager.other_site(ssh).unwrap();
    manager.accept_other_site(ssh, shown.finding).await.unwrap();
    manager.session(ssh, None).await.unwrap();
    assert_eq!(manager.site(site).unwrap().site.identity, Some(third));
    assert_eq!(manager.other_site(ssh), None);
    // The other connection still leads to the old site.
    let error = manager.session(agent, None).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::IdentityMismatch);
}

#[tokio::test(start_paused = true)]
async fn the_reason_for_a_failure_is_kept_until_it_works() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    world.ssh.fail_next_open(rejected());
    let ssh = add(&manager, site, &world.ssh).await;
    reach(&manager, site, ConnectionStatus::ActionNeeded).await;
    assert_eq!(manager.site(site).unwrap().problems[&ssh], "Rejected.");
    manager.test_profile(ssh).await.unwrap();
    assert!(manager.site(site).unwrap().problems.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_site_whose_database_was_down_comes_back_by_itself() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    for _ in 0..7 {
        world.ssh.fail_next_open(WpKeepError::harmless(
            ErrorCode::WordpressError,
            "WordPress can't reach its database.",
        ));
    }
    add(&manager, site, &world.ssh).await;
    reach(&manager, site, ConnectionStatus::Offline).await;
    reach(&manager, site, ConnectionStatus::Ready).await;
}

#[tokio::test(start_paused = true)]
async fn accepting_a_server_retries_only_what_waited_for_it() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    world
        .ssh
        .fail_next_open(WpKeepError::harmless(ErrorCode::HostKeyUnknown, "Unknown."));
    world.agent.fail_next_open(rejected());
    add(&manager, site, &world.ssh).await;
    add(&manager, site, &world.agent).await;
    reach(&manager, site, ConnectionStatus::ActionNeeded).await;
    manager.server_accepted();
    reach(&manager, site, ConnectionStatus::Degraded).await;
    assert_eq!((world.ssh.opens(), world.agent.opens()), (2, 1));
}

#[tokio::test(start_paused = true)]
async fn the_log_tells_what_happened_without_the_password() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("Shop")).await.unwrap().id;
    let profile = add(&manager, site, &world.ssh).await;
    reach(&manager, site, ConnectionStatus::Ready).await;
    save_password(&manager, profile, "wrong").await;
    reach(&manager, site, ConnectionStatus::ActionNeeded).await;

    let lines = manager.log(profile).unwrap();
    let kinds: Vec<_> = lines.iter().map(|line| line.kind).collect();
    assert_eq!(kinds.first(), Some(&LogKind::Step));
    assert!(kinds.contains(&LogKind::Connected));
    assert_eq!(kinds.last(), Some(&LogKind::Failed));
    let secret = world.ssh.password();
    assert!(lines.iter().all(|line| !line.text.contains(&*secret)));

    manager.remove_profile(profile).await.unwrap();
    assert!(manager.log(profile).is_err());
}

async fn set_up_key(manager: &ConnectionManager, profile: ProfileId, password: &str) {
    let password = SecretBytes::new(password.as_bytes().to_vec());
    manager.set_up_key(profile, password).await.unwrap();
}

async fn empty_profile(manager: &ConnectionManager, name: &str) -> (SiteId, ProfileId) {
    let site = manager.add_site(details(name)).await.unwrap().id;
    let profile = manager
        .add_profile(site, AdapterKind::SSH, BTreeMap::new())
        .await
        .unwrap();
    (site, profile.id)
}

#[tokio::test(start_paused = true)]
async fn one_key_replaces_the_password_on_every_server() {
    let world = World::new();
    let manager = world.manager().await;
    let (first, first_profile) = empty_profile(&manager, "A").await;
    let (second, second_profile) = empty_profile(&manager, "B").await;
    // At the same time, so that both find no key yet.
    set_up_key(&manager, first_profile, &world.ssh.password()).await;
    set_up_key(&manager, second_profile, &world.ssh.password()).await;
    reach(&manager, first, ConnectionStatus::Ready).await;
    reach(&manager, second, ConnectionStatus::Ready).await;

    let keys = world.ssh.installed_keys();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0], keys[1]);
    for (site, profile) in [(first, first_profile), (second, second_profile)] {
        let purpose = Purpose {
            site_id: site,
            profile_id: profile,
            adapter: AdapterKind::SSH,
        };
        let credential = manager.profile(profile).unwrap().credential.unwrap();
        let saved = world.credentials.lease(credential, &purpose).await.unwrap();
        assert_eq!(saved.kind, CredentialKind::SshPrivateKey);
        assert_eq!(saved.expose(), keys[0]);
        assert_eq!(world.credentials.count(site), 1);
    }

    // The key alone is enough after a restart.
    drop(manager);
    let manager = world.manager().await;
    manager.connect(first);
    reach(&manager, first, ConnectionStatus::Ready).await;
    assert_eq!(world.ssh.installed_keys().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_password_waits_in_memory_for_the_fingerprint() {
    let world = World::new();
    let manager = world.manager().await;
    let (site, profile) = empty_profile(&manager, "A").await;
    world.ssh.fail_next_open(WpKeepError::harmless(
        ErrorCode::HostKeyUnknown,
        "Unknown server.",
    ));
    set_up_key(&manager, profile, &world.ssh.password()).await;
    reach(&manager, site, ConnectionStatus::ActionNeeded).await;
    assert_eq!(world.credentials.count(site), 0);
    assert_eq!(manager.profile(profile).unwrap().credential, None);

    manager.server_accepted();
    reach(&manager, site, ConnectionStatus::Ready).await;
    assert_eq!(world.ssh.installed_keys().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_refused_password_is_forgotten_and_the_old_login_stays() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("A")).await.unwrap().id;
    let profile = add(&manager, site, &world.ssh).await;
    reach(&manager, site, ConnectionStatus::Ready).await;

    set_up_key(&manager, profile, "wrong").await;
    reach(&manager, site, ConnectionStatus::ActionNeeded).await;
    assert!(world.ssh.installed_keys().is_empty());

    // This uses the saved password, not the wrong one again.
    manager.test_profile(profile).await.unwrap();
    assert!(world.ssh.installed_keys().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_waiting_password_never_goes_to_another_server() {
    let world = World::new();
    let manager = world.manager().await;
    let (site, profile) = empty_profile(&manager, "A").await;
    world.ssh.fail_next_open(WpKeepError::harmless(
        ErrorCode::HostKeyUnknown,
        "Unknown server.",
    ));
    set_up_key(&manager, profile, &world.ssh.password()).await;
    reach(&manager, site, ConnectionStatus::ActionNeeded).await;

    let other = BTreeMap::from([("host".to_owned(), "other.example.com".to_owned())]);
    manager.update_profile(profile, other, true).await.unwrap();
    let error = manager.test_profile(profile).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::CredentialNotFound);
    assert!(world.ssh.installed_keys().is_empty());
}

#[tokio::test(start_paused = true)]
async fn another_kind_of_connection_can_start_with_the_same_login() {
    let world = World::new();
    let manager = world.manager().await;
    let site = manager.add_site(details("Bakery")).await.unwrap().id;
    let ssh = add(&manager, site, &world.ssh).await;
    let settings = BTreeMap::from([("host".to_owned(), "example.com".to_owned())]);

    let added = manager
        .add_with_same_login(ssh, AdapterKind::AGENT, settings.clone())
        .await
        .unwrap();
    assert_eq!(added.settings, settings);
    let first = manager.profile(ssh).unwrap().credential.unwrap();
    let second = added.credential.unwrap();
    assert_ne!(first, second);

    // Each works without the other.
    manager.remove_profile(ssh).await.unwrap();
    let purpose = Purpose {
        site_id: site,
        profile_id: added.id,
        adapter: AdapterKind::AGENT,
    };
    let login = world.credentials.lease(second, &purpose).await.unwrap();
    assert_eq!(login.kind, CredentialKind::Password);
    assert_eq!(login.expose(), world.ssh.password().as_bytes());

    // Without a login there is nothing to copy, and nothing is added.
    manager.delete_credential(added.id).await.unwrap();
    let error = manager
        .add_with_same_login(added.id, AdapterKind::SSH, settings)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::CredentialNotFound);
    assert_eq!(manager.site(site).unwrap().profiles.len(), 1);
}
