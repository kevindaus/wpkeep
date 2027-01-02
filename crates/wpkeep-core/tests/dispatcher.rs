//! Operations through two fake adapters. The caller never names one.
#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};
use wpkeep_core::{
    connections::{ConnectionManager, Services, SiteDetails},
    contracts::{
        Adapter, AdapterKind, CapabilityId, CapabilityService, CapabilityState, ConfirmationToken,
        Connection, ConnectionExt, CredentialKind, Effect, Environment, ErrorCode, ExecuteOptions,
        Operation, OperationId, OperationRun, ProfileId, RetryPolicy, Risk, RunState, RunStore,
        SecretBytes, SiteId, Validate, WpKeepError,
    },
    operations::{
        Agreement, Beside, CronRun, CronRunOutput, Dispatcher, FilePath, FilesList, FilesUpload,
        FilesUploadInput, NoInput, PluginsList, Registry, RegistryError, SiteConnection,
        SystemInfo,
    },
};
use wpkeep_testkit::{FakeAdapter, FakeAuthentication, FakeStore};

/// Stands in for the changes that arrive in Phase 9.
struct Update;

#[derive(Clone, Serialize, Deserialize)]
struct UpdateInput {
    plugin: String,
}

impl Validate for UpdateInput {
    fn validate(&self) -> Result<(), String> {
        (!self.plugin.is_empty())
            .then_some(())
            .ok_or_else(|| "name a plugin".to_owned())
    }
}

impl Operation for Update {
    type Input = UpdateInput;
    type Output = NoInput;
    const ID: OperationId = OperationId::from_static("example.update");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = Duration::from_secs(300);
    const RETRY: RetryPolicy = RetryPolicy {
        max_attempts: 1,
        safe_to_repeat: false,
    };
    const RECONCILE: Option<OperationId> = Some(PluginsList::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("example.update")]
    }
}

struct World {
    store: Arc<FakeStore>,
    manager: Arc<ConnectionManager>,
    dispatcher: Arc<Dispatcher>,
    ssh: FakeAdapter,
    agent: FakeAdapter,
    site: SiteId,
    profiles: Vec<ProfileId>,
}

impl World {
    async fn new(environment: Environment) -> Self {
        let adapter = |kind, php: &str| {
            FakeAdapter::new(
                kind,
                [
                    (SystemInfo::ID, info(php)),
                    (PluginsList::ID, json!({ "plugins": [] })),
                    (Update::ID, json!({})),
                    (CronRun::ID, json!("ran")),
                    (
                        FilesUpload::ID,
                        json!({ "hash": "0".repeat(64), "old": null }),
                    ),
                    (FilesList::ID, json!({ "entries": [], "has_more": false })),
                ],
            )
        };
        let ssh = adapter(AdapterKind::SSH, "from-ssh");
        let agent = adapter(AdapterKind::AGENT, "from-agent");
        let store = Arc::new(FakeStore::default());
        let credentials = Arc::new(FakeAuthentication::default());
        let manager = Arc::new(
            ConnectionManager::load(Services {
                store: store.clone(),
                credentials: credentials.clone(),
                authentication: credentials,
                adapters: vec![Arc::new(ssh.clone()), Arc::new(agent.clone())],
            })
            .await
            .unwrap(),
        );
        let registry = Registry::standard()
            .and_then(Registry::with::<Update>)
            .and_then(Registry::checked)
            .unwrap();
        let dispatcher = Arc::new(Dispatcher::new(manager.clone(), registry, store.clone()));

        let details = SiteDetails {
            name: "A".to_owned(),
            url: "https://example.com".to_owned(),
            environment,
            linked_site: None,
            category: None,
            tags: Vec::new(),
        };
        let site = manager.add_site(details).await.unwrap().id;
        let mut profiles = Vec::new();
        // Added in the wrong order on purpose. The site's order must win.
        for adapter in [&agent, &ssh] {
            let profile = manager
                .add_profile(site, adapter.kind(), BTreeMap::new())
                .await
                .unwrap()
                .id;
            let secret = SecretBytes::new(adapter.password().into_bytes());
            manager
                .set_credential(profile, CredentialKind::Password, secret)
                .await
                .unwrap();
            manager.session(profile, None).await.unwrap();
            profiles.insert(0, profile);
        }
        Self {
            store,
            manager,
            dispatcher,
            ssh,
            agent,
            site,
            profiles,
        }
    }

    fn connection(&self) -> SiteConnection {
        self.dispatcher.connection(self.site).unwrap()
    }

    async fn last_run(&self) -> OperationRun {
        self.store.recent_runs(1).await.unwrap().remove(0)
    }

    fn agree(&self, plugin: &str) -> ExecuteOptions {
        ExecuteOptions {
            confirmation: Some(
                self.dispatcher
                    .confirm(self.site, &Update::ID, json!({ "plugin": plugin }))
                    .unwrap(),
            ),
            ..ExecuteOptions::default()
        }
    }
}

fn info(php: &str) -> Value {
    json!({ "wordpress_version": "7.0", "php_version": php, "php_source": "website", "multisite": false })
}

fn update(plugin: &str) -> UpdateInput {
    UpdateInput {
        plugin: plugin.to_owned(),
    }
}

fn lost(effect: Effect) -> WpKeepError {
    WpKeepError::new(ErrorCode::ConnectionLost, effect, "Lost.")
}

#[tokio::test(start_paused = true)]
async fn both_operations_run_through_the_preferred_adapter() {
    let world = World::new(Environment::Production).await;
    let site = world.connection();

    let info = site
        .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(info.result.unwrap().php_version, "from-ssh");
    assert_eq!(info.meta.adapter, Some(AdapterKind::SSH));
    let plugins = site
        .execute::<PluginsList>(NoInput {}, ExecuteOptions::default())
        .await;
    assert!(plugins.result.unwrap().plugins.is_empty());

    let run = world.last_run().await;
    assert_eq!(run.id, plugins.meta.run_id);
    assert_eq!(run.state, RunState::Succeeded);
    assert_eq!(
        (run.site_name.as_str(), run.operation),
        ("A", PluginsList::ID)
    );
    assert!(run.ended_at.is_some());
}

#[tokio::test(start_paused = true)]
async fn the_second_adapter_is_used_when_the_first_cannot_connect() {
    let world = World::new(Environment::Production).await;
    let ssh = world
        .manager
        .session(world.profiles[0], None)
        .await
        .unwrap();
    for _ in 0..3 {
        world.ssh.fail_next_open(lost(Effect::None));
    }
    world
        .manager
        .report_failure(world.profiles[0], &ssh, &lost(Effect::None))
        .await;

    let outcome = world
        .connection()
        .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(outcome.result.unwrap().php_version, "from-agent");
    assert_eq!(outcome.meta.adapter, Some(AdapterKind::AGENT));
    assert_eq!(outcome.meta.attempts, 1);
}

#[tokio::test(start_paused = true)]
async fn a_read_is_repeated_three_times_before_the_second_adapter() {
    let world = World::new(Environment::Production).await;
    for _ in 0..3 {
        // Reads cannot change anything, so "unknown" is harmless here.
        world.ssh.fail_next_run(lost(Effect::Unknown));
    }
    let outcome = world
        .connection()
        .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(outcome.result.unwrap().php_version, "from-agent");
    assert_eq!(outcome.meta.attempts, 4);
}

#[tokio::test(start_paused = true)]
async fn a_change_moves_on_only_when_nothing_happened() {
    let world = World::new(Environment::Staging).await;
    let site = world.connection();
    world.ssh.fail_next_run(lost(Effect::None));
    let outcome = site
        .execute::<Update>(update("a"), ExecuteOptions::default())
        .await;
    assert!(outcome.result.is_ok());
    assert_eq!(world.agent.runs().len(), 1);

    for effect in [Effect::Unknown, Effect::Partial] {
        world.ssh.fail_next_run(lost(effect));
        let outcome = site
            .execute::<Update>(update("a"), ExecuteOptions::default())
            .await;
        let error = outcome.result.unwrap_err();
        assert_eq!(error.effect, effect);
        assert_eq!(outcome.meta.attempts, 1);
        if effect == Effect::Unknown {
            assert_eq!(error.code, ErrorCode::OutcomeUnknown);
            assert_eq!(world.last_run().await.state, RunState::OutcomeUnknown);
        }
    }
    assert_eq!(world.agent.runs().len(), 1, "no fallback");
}

#[tokio::test(start_paused = true)]
async fn a_change_that_runs_out_of_time_has_an_unknown_outcome() {
    let world = World::new(Environment::Staging).await;
    world.ssh.set_delay(Duration::from_secs(60));
    let options = ExecuteOptions {
        timeout: Some(Duration::from_secs(10)),
        ..ExecuteOptions::default()
    };
    let started = Instant::now();
    let outcome = world
        .connection()
        .execute::<Update>(update("a"), options)
        .await;
    assert_eq!(outcome.result.unwrap_err().code, ErrorCode::OutcomeUnknown);
    assert_eq!(started.elapsed().as_secs(), 10);
    assert!(world.agent.runs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_caller_can_cancel_but_not_extend_the_limit() {
    let world = World::new(Environment::Production).await;
    world.ssh.set_delay(Duration::from_secs(3600));
    let site = world.connection();
    let options = ExecuteOptions {
        timeout: Some(Duration::from_secs(600)),
        ..ExecuteOptions::default()
    };
    let started = Instant::now();
    let outcome = site.execute::<SystemInfo>(NoInput {}, options).await;
    assert_eq!(
        outcome.result.unwrap_err().code,
        ErrorCode::OperationTimedOut
    );
    assert_eq!(started.elapsed(), SystemInfo::TIMEOUT);

    let options = ExecuteOptions::default();
    let cancel = options.cancel.clone();
    let (outcome, ()) = tokio::join!(site.execute::<SystemInfo>(NoInput {}, options), async {
        sleep(Duration::from_secs(1)).await;
        cancel.cancel();
    });
    assert_eq!(outcome.result.unwrap_err().code, ErrorCode::Cancelled);
    assert_eq!(world.last_run().await.state, RunState::Cancelled);
}

#[tokio::test(start_paused = true)]
async fn a_production_change_needs_a_confirmation_for_exactly_that_change() {
    let world = World::new(Environment::Production).await;
    let site = world.connection();
    let missing = site
        .execute::<Update>(update("a"), ExecuteOptions::default())
        .await;
    let other = site.execute::<Update>(update("b"), world.agree("a")).await;
    let late = world.agree("a");
    sleep(Duration::from_secs(301)).await;
    let late = site.execute::<Update>(update("a"), late).await;
    for outcome in [missing, other, late] {
        let error = outcome.result.unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfirmationRequired);
    }
    assert!(world.ssh.runs().is_empty());

    let agreed = world.agree("a");
    let first = site.execute::<Update>(update("a"), agreed.clone()).await;
    assert!(first.result.is_ok());
    let again = site.execute::<Update>(update("a"), agreed).await;
    assert_eq!(
        again.result.unwrap_err().code,
        ErrorCode::ConfirmationRequired
    );
}

#[tokio::test(start_paused = true)]
async fn a_paused_site_runs_nothing() {
    let world = World::new(Environment::Production).await;
    world.manager.set_paused(world.site, true).await.unwrap();
    let outcome = world
        .connection()
        .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(outcome.result.unwrap_err().code, ErrorCode::PolicyBlocked);
    assert!(world.ssh.runs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_adapter_that_may_not_is_skipped_and_explains_itself() {
    let world = World::new(Environment::Production).await;
    let site = world.connection();
    world
        .ssh
        .set_capability(SystemInfo::ID, CapabilityState::Denied);
    let outcome = site
        .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(outcome.meta.adapter, Some(AdapterKind::AGENT));
    assert!(world.ssh.runs().is_empty());

    world
        .agent
        .set_capability(PluginsList::ID, CapabilityState::Unsupported);
    world
        .ssh
        .set_capability(PluginsList::ID, CapabilityState::Denied);
    let outcome = site
        .execute::<PluginsList>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(
        outcome.result.unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(outcome.meta.attempts, 0);
}

#[tokio::test(start_paused = true)]
async fn a_refusal_during_use_replaces_the_probe() {
    let world = World::new(Environment::Production).await;
    let site = world.connection();
    let capability = CapabilityId::from_static("system.info");
    world.dispatcher.refresh(world.site).await.unwrap();
    let state = || {
        site.capabilities()
            .state_for(&capability, &AdapterKind::SSH)
    };
    assert_eq!(state(), CapabilityState::Supported);

    let denied = WpKeepError::harmless(ErrorCode::PermissionDenied, "No.");
    world.ssh.fail_next_run(denied);
    let outcome = site
        .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(outcome.meta.adapter, Some(AdapterKind::AGENT));
    assert_eq!(state(), CapabilityState::Denied);
    assert_eq!(
        site.capabilities().state(&capability),
        CapabilityState::Supported
    );

    world.dispatcher.invalidate(world.site);
    assert_eq!(state(), CapabilityState::Unverified);
}

#[tokio::test(start_paused = true)]
async fn what_a_site_answers_is_not_trusted() {
    let world = World::new(Environment::Production).await;
    let bad = [json!({}), info("8.4\u{1b}[31m"), info(&"8".repeat(100))];
    for answer in bad {
        world.ssh.set_answer(SystemInfo::ID, answer.clone());
        world.agent.set_answer(SystemInfo::ID, answer);
        let outcome = world
            .connection()
            .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
            .await;
        assert_eq!(outcome.result.unwrap_err().code, ErrorCode::InvalidResponse);
    }
}

#[tokio::test(start_paused = true)]
async fn bad_requests_never_reach_a_site() {
    let world = World::new(Environment::Staging).await;
    let site = world.connection();
    let run = |id: OperationId, input| {
        let site = &site;
        async move {
            site.execute_raw(&id, input, ExecuteOptions::default())
                .await
                .result
                .unwrap_err()
                .code
        }
    };
    let unknown = OperationId::from_static("php.eval");
    assert_eq!(run(unknown, json!({})).await, ErrorCode::Unsupported);
    let extra = json!({ "command": "rm" });
    assert_eq!(run(SystemInfo::ID, extra).await, ErrorCode::InvalidInput);
    let empty = json!({ "plugin": "" });
    assert_eq!(run(Update::ID, empty).await, ErrorCode::InvalidInput);
    assert!(world.ssh.runs().is_empty());
    assert!(world.store.recent_runs(10).await.unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn nothing_runs_without_a_record() {
    let world = World::new(Environment::Production).await;
    world.store.set_broken(true);
    let outcome = world
        .connection()
        .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(outcome.result.unwrap_err().code, ErrorCode::StorageFailed);
    assert!(world.ssh.runs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn reads_run_together_and_changes_run_alone() {
    let world = World::new(Environment::Staging).await;
    let site = world.connection();
    // The first use also asks what each connection can do.
    world.dispatcher.refresh(world.site).await.unwrap();
    world.ssh.set_delay(Duration::from_secs(10));
    let read = || site.execute::<SystemInfo>(NoInput {}, ExecuteOptions::default());
    let change = || site.execute::<Update>(update("a"), ExecuteOptions::default());

    let started = Instant::now();
    let (a, b) = tokio::join!(read(), read());
    assert!(a.result.is_ok() && b.result.is_ok());
    assert_eq!(started.elapsed().as_secs(), 10);

    let started = Instant::now();
    let (a, b) = tokio::join!(change(), change());
    assert!(a.result.is_ok() && b.result.is_ok());
    assert_eq!(started.elapsed().as_secs(), 20);

    // A long upload waits for a change that runs, and holds nothing up.
    let upload = async || {
        let input = FilesUploadInput {
            path: "a.zip".to_owned(),
            replace: false,
            without_copy: false,
        };
        site.execute::<FilesUpload>(input, ExecuteOptions::default())
            .await
    };
    let started = Instant::now();
    let (a, b) = tokio::join!(change(), upload());
    assert!(a.result.is_ok() && b.result.is_ok());
    assert_eq!(started.elapsed().as_secs(), 20);
    let started = Instant::now();
    let later = async {
        sleep(Duration::from_secs(1)).await;
        let (a, b) = tokio::join!(change(), upload());
        assert!(a.result.is_ok() && b.result.is_ok());
        started.elapsed().as_secs()
    };
    let (a, waited) = tokio::join!(upload(), later);
    assert!(a.result.is_ok());
    assert!(waited <= 21, "{waited}");
}

#[test]
fn unsafe_definitions_are_refused() {
    struct NoWayBack;
    impl Operation for NoWayBack {
        type Input = NoInput;
        type Output = NoInput;
        const ID: OperationId = OperationId::from_static("core.break");
        const VERSION: u32 = 1;
        const RISK: Risk = Risk::Destructive;
        const TIMEOUT: Duration = Duration::from_secs(1);
        const RETRY: RetryPolicy = RetryPolicy {
            max_attempts: 1,
            safe_to_repeat: false,
        };
        fn requires() -> Vec<CapabilityId> {
            Vec::new()
        }
    }

    assert_eq!(
        Registry::default().with::<NoWayBack>().err(),
        Some(RegistryError::CannotSettle(NoWayBack::ID))
    );
    assert_eq!(
        Registry::standard().unwrap().with::<SystemInfo>().err(),
        Some(RegistryError::Duplicate(SystemInfo::ID))
    );
    assert_eq!(
        Registry::default()
            .with::<Update>()
            .and_then(Registry::checked)
            .err(),
        Some(RegistryError::BadReconcile(Update::ID))
    );
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_may_not_be_opened_does_not_block_the_others() {
    let world = World::new(Environment::Production).await;
    let site = world.connection();
    let list = || site.execute::<FilesList>(FilePath::default(), ExecuteOptions::default());
    world
        .agent
        .set_capability(FilesList::ID, CapabilityState::Unsupported);

    let denied = WpKeepError::harmless(ErrorCode::PermissionDenied, "No.");
    world.ssh.fail_next_run(denied);
    let error = list().await.result.unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    assert!(list().await.result.is_ok());
}

#[tokio::test(start_paused = true)]
async fn work_that_holds_a_site_keeps_every_other_change_out() {
    let world = World::new(Environment::Production).await;
    let connection = world.dispatcher.connection(world.site).unwrap();
    let change = async |hold| {
        let input = UpdateInput {
            plugin: "a".to_owned(),
        };
        let value = serde_json::to_value(&input).unwrap();
        let options = ExecuteOptions {
            confirmation: Some(
                world
                    .dispatcher
                    .confirm(world.site, &Update::ID, value)
                    .unwrap(),
            ),
            hold,
            ..ExecuteOptions::default()
        };
        let outcome = connection.execute::<Update>(input, options).await;
        outcome.result.map_err(|error| error.code)
    };
    let hold = world.dispatcher.hold(world.site).unwrap();
    assert!(world.dispatcher.hold(world.site).is_err());
    assert_eq!(change(None).await.unwrap_err(), ErrorCode::PolicyBlocked);
    assert!(change(Some(hold.id())).await.is_ok());
    let read = connection.execute::<SystemInfo>(NoInput {}, ExecuteOptions::default());
    assert!(read.await.result.is_ok());

    let old = hold.id();
    drop(hold);
    assert!(change(None).await.is_ok());
    let _next = world.dispatcher.hold(world.site).unwrap();
    assert!(change(Some(old)).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn work_beside_the_connections_follows_the_same_rules() {
    let world = World::new(Environment::Production).await;
    let run = async |token: Option<&ConfirmationToken>| {
        let work = async {
            sleep(Duration::from_secs(5)).await;
            Ok(Beside::Done(CronRunOutput::Asked))
        };
        world
            .dispatcher
            .run_beside::<CronRun>(world.site, Agreement::Now(token), work)
            .await
            .map(|_| ())
            .map_err(|error| error.code)
    };
    let agree = || {
        let confirm = world
            .dispatcher
            .confirm(world.site, &CronRun::ID, json!({}));
        confirm.unwrap()
    };
    assert_eq!(run(None).await, Err(ErrorCode::ConfirmationRequired));
    assert!(world.store.recent_runs(1).await.unwrap().is_empty());

    let token = agree();
    assert_eq!(run(Some(&token)).await, Ok(()));
    assert_eq!(world.last_run().await.operation, CronRun::ID);
    assert_eq!(world.last_run().await.state, RunState::Succeeded);
    // It works once.
    assert_eq!(
        run(Some(&token)).await,
        Err(ErrorCode::ConfirmationRequired)
    );

    // A change keeps it away, and doesn't use up the user's agreement.
    world.dispatcher.refresh(world.site).await.unwrap();
    world.ssh.set_delay(Duration::from_secs(10));
    let token = agree();
    let site = world.connection();
    let change = site.execute::<Update>(update("a"), world.agree("a"));
    let meanwhile = async {
        sleep(Duration::from_secs(1)).await;
        run(Some(&token)).await
    };
    let (changed, refused) = tokio::join!(change, meanwhile);
    assert!(changed.result.is_ok());
    assert_eq!(refused, Err(ErrorCode::PolicyBlocked));
    assert_eq!(run(Some(&token)).await, Ok(()));

    // What the user agreed to once keeps away too, and leaves no record.
    let unattended = async || {
        world
            .dispatcher
            .run_beside::<CronRun>(world.site, Agreement::Standing, async {
                Ok(Beside::Done(CronRunOutput::Asked))
            })
            .await
    };
    let change = site.execute::<Update>(update("a"), world.agree("a"));
    let meanwhile = async {
        sleep(Duration::from_secs(1)).await;
        unattended().await.map_err(|error| error.code)
    };
    let (_, refused) = tokio::join!(change, meanwhile);
    assert_eq!(refused, Err(ErrorCode::PolicyBlocked));
    let before = world.store.recent_runs(100).await.unwrap().len();
    unattended().await.unwrap();
    assert_eq!(world.store.recent_runs(100).await.unwrap().len(), before);

    // Nobody has to wait for a read.
    let token = agree();
    let read = site.execute::<SystemInfo>(NoInput {}, ExecuteOptions::default());
    let (read, ran) = tokio::join!(read, run(Some(&token)));
    assert!(read.result.is_ok() && ran.is_ok());

    // Work that holds the site keeps it away too.
    let hold = world.dispatcher.hold(world.site).unwrap();
    let token = agree();
    assert_eq!(run(Some(&token)).await, Err(ErrorCode::PolicyBlocked));
    drop(hold);
    assert_eq!(run(Some(&token)).await, Ok(()));

    world.manager.set_paused(world.site, true).await.unwrap();
    assert_eq!(run(None).await, Err(ErrorCode::PolicyBlocked));
}

#[tokio::test(start_paused = true)]
async fn a_connection_helps_when_work_beside_it_finds_no_way_in() {
    let world = World::new(Environment::Production).await;
    let run = async || {
        let work = async {
            let refused = WpKeepError::harmless(ErrorCode::RequestRejected, "Refused.");
            Ok(Beside::NoWayIn(refused))
        };
        world
            .dispatcher
            .run_beside::<CronRun>(world.site, Agreement::Standing, work)
            .await
    };
    assert_eq!(run().await, Ok(CronRunOutput::Ran));
    let old = WpKeepError::harmless(ErrorCode::WpCliFailed, "Too old.");
    world.ssh.fail_next_run(old.clone());
    world.agent.fail_next_run(old);
    assert_eq!(run().await.unwrap_err().message, "Refused. Too old.");
    // The agent would do it too, but a crash isn't repeated elsewhere.
    let crash = WpKeepError::new(ErrorCode::WordpressError, Effect::Partial, "It crashed.");
    world.ssh.fail_next_run(crash);
    assert_eq!(run().await.unwrap_err().message, "It crashed.");
}
