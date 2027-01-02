//! Tests against the agent on real web servers. They only run through
//! `tests/server/run.sh`.

use std::{
    collections::BTreeMap,
    env, fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use ed25519_dalek::SigningKey;
use reqwest::Certificate;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::time::Instant;
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        Adapter, AdapterKind, AdapterSession, AgentId, CapabilityState, ConnectionProfile,
        CredentialKind, CredentialRef, Effect, ErrorCode, IdentityStrength, Operation, OperationId,
        ProfileId, ProfileState, Result, RunContext, RunId, SecretBytes, ServerAddress, SiteId,
        Verification,
    },
    operations::{
        CronStatus, ErrorLog, PhpSource, PluginsList, PluginsListOutput, PluginsUpdate,
        Registration, SiteCheck, SiteCheckOutput, SiteHealth, SiteHealthOutput, SystemInfo,
        SystemInfoOutput, ThemeState, ThemesList, ThemesListOutput,
    },
};
use wpkeep_ssh::SshAdapter;
use wpkeep_testkit::{
    AdapterUnderTest, FakeAuthentication, FakeStore, SECRET_MARKER, broken_adapter_rules,
};

use crate::{
    AgentAdapter, AgentAddress, AgentClient, AgentPlace, Call, NewAgent, agent_zip,
    answer::read,
    client::{Sent, body},
    new_agent,
    signing::{encode, hash},
    support::{TestKeys, TestSigner, app_key, own_key, vectors},
};

mod sites;
mod updates;

struct Target {
    name: String,
    site: String,
    /// Where the site's files are on this computer.
    files: String,
    address: AgentAddress,
    client: AgentClient,
}

fn targets() -> Vec<Target> {
    let files = env::var("WPKEEP_AGENT_FILES").unwrap();
    let certificate = fs::read(format!("{files}/cert.pem")).unwrap();
    env::var("WPKEEP_AGENT_TARGETS")
        .unwrap()
        .split_whitespace()
        .map(|target| {
            let (name, site) = target.split_once('=').unwrap();
            let authority = Certificate::from_pem(&certificate).unwrap();
            Target {
                name: name.to_owned(),
                site: site.to_owned(),
                files: format!("{files}/{name}"),
                address: address(site, vectors().agent),
                client: AgentClient::trusting(vec![authority]).unwrap(),
            }
        })
        .collect()
}

fn address(site: &str, agent: AgentId) -> AgentAddress {
    let key = own_key().verifying_key().to_bytes();
    let place = AgentPlace::beside(site, "agent", agent).unwrap();
    AgentAddress::new(place, &key).unwrap()
}

fn call(operation: &'static str) -> Call {
    Call {
        operation: OperationId::from_static(operation),
        version: 1,
        run: RunId::random(),
        input: json!({}),
    }
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

impl Target {
    async fn ask(&self, call: &Call) -> Result<Value> {
        self.client
            .send(&self.address, &TestSigner(app_key()), call)
            .await
    }

    async fn signed(&self, timestamp: i64) -> Sent {
        let body = body(&call("system.status"));
        Sent::new(
            self.address.place(),
            &TestSigner(app_key()),
            body,
            timestamp,
        )
        .await
        .unwrap()
    }

    /// The agent must say nothing at all, except no.
    async fn refuses(&self, to: &AgentAddress, sent: &Sent, why: &str) {
        let received = self.client.deliver(to.place(), sent).await.unwrap();
        let name = &self.name;
        assert_eq!(received.status, 401, "{name}, {why}");
        assert!(received.body.is_empty(), "{name}, {why}");
        assert!(
            !received.headers.contains_key("x-wpkeep-signature"),
            "{name}, {why}"
        );
        assert!(
            !received.headers.contains_key("x-powered-by"),
            "{name}, {why}"
        );
        let logged = self.log();
        let last = logged.lines().last().unwrap();
        assert!(last.ends_with(&format!("refused: {why}")), "{name}: {last}");
    }

    fn log(&self) -> String {
        fs::read_to_string(format!("{}/agent/state/agent-log.php", self.files)).unwrap()
    }
}

/// Every site has its own agent, so they can be tested side by side.
#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_accepts_only_fresh_signed_requests() {
    let targets = targets();
    assert!(!targets.is_empty());
    let mut running = tokio::task::JoinSet::new();
    for target in targets {
        running.spawn(async move { check(&target).await });
    }
    running.join_all().await;
}

async fn check(target: &Target) {
    let status = target.ask(&call("system.status")).await.unwrap();
    let version = target.name.split(['/', '-']).nth(1).unwrap();
    assert!(status["php_version"].as_str().unwrap().starts_with(version));

    changed_requests(target).await;
    repeated_requests(target).await;
    requests_it_understands(target).await;
    private_files(target).await;
    broken_state(target).await;
    // Last, because nothing gets through after it.
    too_many_requests(target).await;
}

async fn changed_requests(target: &Target) {
    let address = &target.address;
    let good = target.signed(now()).await;

    let mut sent = good.clone();
    sent.body.push(b' ');
    target.refuses(address, &sent, "signature").await;
    let mut sent = good.clone();
    sent.timestamp += 1;
    target.refuses(address, &sent, "signature").await;
    let mut sent = good.clone();
    sent.nonce = target.signed(now()).await.nonce;
    target.refuses(address, &sent, "signature").await;
    let mut sent = good.clone();
    sent.signature = "A".repeat(86);
    target.refuses(address, &sent, "signature").await;
    let mut sent = good.clone();
    sent.signature = String::new();
    target.refuses(address, &sent, "format").await;
    let mut sent = good.clone();
    sent.nonce = "short".to_owned();
    target.refuses(address, &sent, "format").await;

    // Signed for another agent, which may be on the same server.
    let other = self::address(&target.site, AgentId::random());
    target.refuses(&other, &good, "agent").await;

    // Signed by a key that this agent doesn't know.
    let body = body(&call("system.status"));
    let sent = Sent::new(address.place(), &TestSigner(own_key()), body, now())
        .await
        .unwrap();
    target.refuses(address, &sent, "signature").await;

    // Signed for another path on the same site.
    let elsewhere = AgentPlace::beside(&target.site, "agent/other", vectors().agent).unwrap();
    let sent = Sent::new(&elsewhere, &TestSigner(app_key()), good.body.clone(), now())
        .await
        .unwrap();
    target.refuses(address, &sent, "signature").await;

    for wrong in [now() - 125, now() + 125] {
        let sent = target.signed(wrong).await;
        target.refuses(address, &sent, "time").await;
    }
}

async fn repeated_requests(target: &Target) {
    let sent = target.signed(now() - 100).await;
    let mut running = tokio::task::JoinSet::new();
    for _ in 0..10 {
        let (client, address, sent) = (target.client.clone(), target.address.clone(), sent.clone());
        running.spawn(async move {
            let received = client.deliver(address.place(), &sent).await.unwrap();
            read(received, &address, &sent.nonce).is_ok()
        });
    }
    let accepted = running
        .join_all()
        .await
        .into_iter()
        .filter(|ok| *ok)
        .count();
    assert_eq!(accepted, 1, "{}", target.name);
    target.refuses(&target.address, &sent, "repeated").await;
}

async fn requests_it_understands(target: &Target) {
    let code = async |call: Call| target.ask(&call).await.unwrap_err().code;
    let name = &target.name;
    assert_eq!(
        code(call("plugins.list")).await,
        ErrorCode::NotGranted,
        "{name}"
    );
    // Granted, and from a newer WPKeep.
    assert_eq!(
        code(call("made.up")).await,
        ErrorCode::AgentIncompatible,
        "{name}"
    );
    let newer = Call {
        version: 2,
        ..call("system.status")
    };
    assert_eq!(code(newer).await, ErrorCode::AgentIncompatible, "{name}");
    let odd = Call {
        input: json!("text"),
        ..call("system.status")
    };
    assert_eq!(code(odd).await, ErrorCode::InvalidInput, "{name}");
    // About as large as a request may be. The agent read it, and refuses it
    // only because this operation takes no input.
    let large = Call {
        input: json!({"a": "x".repeat(990_000)}),
        ..call("system.status")
    };
    assert_eq!(code(large).await, ErrorCode::InvalidInput, "{name}");
    assert!(target.log().contains("ok system.status"), "{name}");
}

/// Nobody can read the agent's settings, keys or log.
async fn private_files(target: &Target) {
    for file in [
        "config.php",
        "state/keys.php",
        "state/agent-log.php",
        "state/rate.php",
        "src/Agent.php",
    ] {
        let answer = target
            .client
            .visit(format!("{}/agent/{file}", target.site).parse().unwrap())
            .await
            .unwrap();
        assert!(
            answer.body.is_empty() || answer.status == 403,
            "{} {file}",
            target.name
        );
        assert!(!String::from_utf8_lossy(&answer.body).contains(&vectors().agent.to_string()));
    }
    let visited = target
        .client
        .visit(target.address.place().url().clone())
        .await
        .unwrap();
    assert_eq!(
        (visited.status.as_u16(), visited.body.len()),
        (401, 0),
        "{}",
        target.name
    );
}

/// An agent that has lost its memory or its keys refuses everything.
async fn broken_state(target: &Target) {
    let config = format!("{}/agent/config.php", target.files);
    let good = fs::read_to_string(&config).unwrap();
    let zeros = "A".repeat(43);
    let key = &good[good.find("appKey").unwrap() + 9..][..43];
    for broken in [
        String::new(),
        good.replace(key, ""),
        good.replace(key, &zeros),
        good.replace("<?php", "<?"),
    ] {
        fs::write(&config, broken).unwrap();
        let sent = target.signed(now()).await;
        target.refuses(&target.address, &sent, "settings").await;
    }
    fs::write(&config, good).unwrap();
    assert!(
        target.ask(&call("system.status")).await.is_ok(),
        "{}",
        target.name
    );
}

async fn too_many_requests(target: &Target) {
    // The minute may end while this runs.
    for _ in 0..130 {
        match target.ask(&call("system.status")).await {
            Ok(_) => {}
            Err(error) => {
                assert_eq!(error.code, ErrorCode::RateLimited, "{}", target.name);
                return;
            }
        }
    }
    panic!("{} never says that it's enough", target.name);
}

struct Reader {
    adapter: Arc<AgentAdapter>,
    profile: ConnectionProfile,
    keys: Arc<TestKeys>,
    wrong: CredentialRef,
}

impl Reader {
    /// The second agent on the same site, which is allowed to read.
    fn new(target: &Target, folder: &str) -> Self {
        let site_id = SiteId::random();
        let (right, wrong) = (CredentialRef::random(), CredentialRef::random());
        let keys = TestKeys([(right, (site_id, app_key())), (wrong, (site_id, own_key()))].into());
        let settings = BTreeMap::from([
            (
                "url".to_owned(),
                format!("{}{folder}/reader/agent.php", target.site),
            ),
            ("agent".to_owned(), vectors().agent.to_string()),
            (
                "key".to_owned(),
                encode(own_key().verifying_key().as_bytes()),
            ),
        ]);
        Self {
            adapter: Arc::new(AgentAdapter::new(target.client.clone())),
            profile: ConnectionProfile {
                id: ProfileId::random(),
                site_id,
                kind: AdapterKind::AGENT,
                enabled: true,
                credential: Some(right),
                settings,
                state: ProfileState::Unverified,
                last_error: None,
                last_checked_at: None,
            },
            keys: Arc::new(keys),
            wrong,
        }
    }

    /// Uses an agent that was just paired.
    fn of(target: &Target, agent: &NewAgent, settings: BTreeMap<String, String>) -> Self {
        let mut reader = Self::new(target, "");
        let site = reader.profile.site_id;
        let credential = reader.profile.credential.unwrap();
        reader.keys = Arc::new(TestKeys([(credential, (site, seed(agent)))].into()));
        reader.profile.settings = settings;
        reader
    }

    async fn open(&self) -> Box<dyn AdapterSession> {
        self.adapter
            .open(&self.profile, self.keys.clone(), &context())
            .await
            .unwrap()
    }
}

fn context() -> RunContext {
    RunContext::new(RunId::random(), Instant::now() + Duration::from_secs(60))
}

async fn read_as<O: Operation>(session: &dyn AdapterSession) -> Result<O::Output> {
    let output = session.run(&O::ID, json!({}), &context()).await?;
    Ok(serde_json::from_value(output).unwrap())
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_shows_the_same_as_wp_cli() {
    let mut running = tokio::task::JoinSet::new();
    for target in targets() {
        running.spawn(async move { compare(&target).await });
    }
    running.join_all().await;
}

async fn compare(target: &Target) {
    let name = &target.name;
    let reader = Reader::new(target, "");
    let session = reader.open().await;
    let session = session.as_ref();

    let root = env::var("WPKEEP_AGENT_FILES").unwrap();
    let home = fs::read_to_string(format!("{root}/expected/{name}/home")).unwrap();
    let identity = session.identify(&context()).await.unwrap();
    assert_eq!(identity.home_url, home.trim(), "{name}");
    assert_eq!(identity.strength, IdentityStrength::Verified);
    assert_eq!(identity.agent_id, Some(vectors().agent));
    let prefix = name.replace(['/', '.', '-'], "_");
    let database = format!("db\0wp\0{prefix}_");
    assert_eq!(
        identity.database_hash.unwrap(),
        crate::signing::hash(database.as_bytes())
    );

    let info = read_as::<SystemInfo>(session).await.unwrap();
    let old = name.contains("7.4") || name.contains("8.1");
    assert_eq!(
        info.wordpress_version,
        if old { "6.0" } else { "7.2" },
        "{name}"
    );
    assert_eq!(info.wordpress_update.as_deref(), Some("9.9"), "{name}");
    assert_eq!(info.php_source, PhpSource::Website);
    assert!(!info.multisite);

    let expected = |what: &str| -> Vec<BTreeMap<String, Value>> {
        let text = fs::read(format!("{root}/expected/{name}/{what}.json")).unwrap();
        serde_json::from_slice(&text).unwrap()
    };
    let update = |row: &BTreeMap<String, Value>| {
        (row["update"] == "available").then(|| row["update_version"].as_str().unwrap().to_owned())
    };
    let word = |row: &BTreeMap<String, Value>, name: &str| {
        row[name].as_str().unwrap_or_default().to_owned()
    };

    let mut found: Vec<_> = read_as::<PluginsList>(session)
        .await
        .unwrap()
        .plugins
        .into_iter()
        .map(|p| (p.file, p.name, p.version, p.active, p.update))
        .collect();
    let mut wp_cli: Vec<_> = expected("plugins")
        .iter()
        .filter(|row| row["status"] != "must-use" && row["status"] != "dropin")
        .map(|row| {
            let active = row["status"] == "active";
            (
                word(row, "file"),
                word(row, "title"),
                word(row, "version"),
                active,
                update(row),
            )
        })
        .collect();
    found.sort();
    wp_cli.sort();
    assert_eq!(found, wp_cli, "{name}");
    assert!(
        found.len() >= 3 && found.iter().any(|plugin| plugin.3),
        "{name}"
    );
    assert_eq!(
        found.iter().filter(|plugin| plugin.4.is_some()).count(),
        1,
        "{name}"
    );

    let mut found: Vec<_> = read_as::<ThemesList>(session)
        .await
        .unwrap()
        .themes
        .into_iter()
        .map(|t| (t.folder, t.name, t.version, t.state, t.update))
        .collect();
    let mut wp_cli: Vec<_> = expected("themes")
        .iter()
        .map(|row| {
            let state = match word(row, "status").as_str() {
                "active" => ThemeState::Active,
                "parent" => ThemeState::Parent,
                _ => ThemeState::Inactive,
            };
            (
                word(row, "name"),
                word(row, "title"),
                word(row, "version"),
                state,
                update(row),
            )
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    wp_cli.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(found, wp_cli, "{name}");
    assert!(found.len() >= 3, "{name}");

    let health = read_as::<SiteHealth>(session).await.unwrap();
    let address = Some(home.trim().to_owned());
    assert_eq!(
        health,
        SiteHealthOutput {
            errors_shown: Some(false),
            error_log: Some(ErrorLog::Off),
            registration: Some(Registration::Open {
                role: "editor".to_owned()
            }),
            home: address.clone(),
            address: address.clone(),
            hidden_from_search: Some(true),
        },
        "{name}"
    );

    let tasks = expected("tasks");
    // More can become late while the agent looks.
    let late = || {
        let due = tasks.iter().map(|row| row["time"].as_i64().unwrap());
        due.filter(|due| now() - due > 60).count()
    };
    let before = late();
    let status = read_as::<CronStatus>(session).await.unwrap();
    assert!((before..=late()).contains(&(status.overdue as usize)));
    assert_eq!(status.scheduled as usize, tasks.len(), "{name}");
    assert_eq!(status.overdue_tasks.len(), status.overdue as usize);
    let first = &status.overdue_tasks[0];
    assert_eq!(first.hook, "wpkeep_late", "{name}");
    assert_eq!(first.due_at.unix_timestamp(), 1_767_225_600);
    assert_eq!(status.disabled, Some(false));
    assert_eq!(status.address, address);

    let check = read_as::<SiteCheck>(session).await.unwrap();
    assert_eq!(check.problem, None, "{name}");
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_follows_every_adapter_rule() {
    let mut running = tokio::task::JoinSet::new();
    for target in targets() {
        running.spawn(async move {
            let reader = Reader::new(&target, "");
            let test = AdapterUnderTest {
                adapter: reader.adapter,
                profile: reader.profile,
                authentication: reader.keys,
                wrong_credential: reader.wrong,
                read: PluginsList::ID,
                input: json!({}),
            };
            assert_eq!(
                broken_adapter_rules(&test).await,
                Vec::<String>::new(),
                "{}",
                target.name
            );
        });
    }
    running.join_all().await;
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_explains_sites_with_problems() {
    let places = env::var("WPKEEP_AGENT_PROBLEMS").unwrap();
    let mut running = tokio::task::JoinSet::new();
    for target in targets() {
        if places.split_whitespace().any(|place| place == target.name) {
            running.spawn(async move { problems(&target).await });
        }
    }
    assert_eq!(running.join_all().await.len(), 2);
}

async fn problems(target: &Target) {
    let boom = "wp-content/plugins/boom/boom.php, line 3.";
    // Only the full start fails. Reading works all the same.
    for (site, says) in [
        ("broken", vec!["missing_thing()", boom]),
        ("syntax", vec!["couldn't read", boom]),
        ("memory", vec!["memory", boom]),
        ("stops", vec!["didn't finish"]),
        ("redirects", vec![]),
        ("cached", vec![]),
    ] {
        let place = format!("{} {site}", target.name);
        let session = Reader::new(target, &format!("/{site}")).open().await;
        let session = session.as_ref();
        let list = read_as::<PluginsList>(session).await.unwrap().plugins;
        assert_eq!(
            list.iter().any(|plugin| plugin.active),
            site != "cached",
            "{place}"
        );
        let SiteCheckOutput { problem } = read_as::<SiteCheck>(session).await.unwrap();
        assert_eq!(problem.is_none(), says.is_empty(), "{place}: {problem:?}");
        for word in says {
            let problem = problem.as_ref().unwrap();
            assert!(problem.contains(word), "{place}: {problem}");
            assert!(!problem.contains(SECRET_MARKER), "{place}: {problem}");
        }
    }

    // WordPress doesn't start at all, and the agent still answers.
    for (site, says) in [
        (
            "always",
            "stopped with an error. This happened in wp-content/mu-plugins/start.php, line 2",
        ),
        ("password", "database"),
        ("tables", "no WordPress tables"),
        ("config", "no wp-config.php"),
    ] {
        let place = format!("{} {site}", target.name);
        let session = Reader::new(target, &format!("/{site}")).open().await;
        let error = session.identify(&context()).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::WordpressError, "{place}");
        assert!(error.message.contains(says), "{place}: {}", error.message);
        assert!(!format!("{error:?}").contains(SECRET_MARKER), "{place}");

        let asked = [PluginsList::ID, SiteCheck::ID, PluginsUpdate::ID];
        let states: Vec<_> = session
            .probe(&asked, &context())
            .await
            .unwrap()
            .into_iter()
            .map(|report| report.state)
            .collect();
        assert_eq!(
            states,
            [
                CapabilityState::Unavailable,
                CapabilityState::Supported,
                CapabilityState::Unsupported
            ],
            "{place}"
        );
    }

    let session = Reader::new(target, "/network").open().await;
    let info: SystemInfoOutput = read_as::<SystemInfo>(session.as_ref()).await.unwrap();
    assert!(info.multisite, "{}", target.name);
    let list: PluginsListOutput = read_as::<PluginsList>(session.as_ref()).await.unwrap();
    let plain = list
        .plugins
        .iter()
        .find(|p| p.file == "plain/plain.php")
        .unwrap();
    assert!(plain.active, "{}", target.name);
    let _: ThemesListOutput = read_as::<ThemesList>(session.as_ref()).await.unwrap();
    let health = read_as::<SiteHealth>(session.as_ref()).await.unwrap();
    assert_eq!(health.registration, Some(Registration::Closed));

    let session = Reader::new(target, "/debug").open().await;
    let health = read_as::<SiteHealth>(session.as_ref()).await.unwrap();
    assert_eq!(health.errors_shown, Some(true), "{}", target.name);
    assert_eq!(health.error_log, Some(ErrorLog::Usual), "{}", target.name);
    let status = read_as::<CronStatus>(session.as_ref()).await.unwrap();
    assert_eq!(status.disabled, Some(true), "{}", target.name);
}

fn seed(agent: &NewAgent) -> SigningKey {
    SigningKey::try_from(agent.key.expose()).unwrap()
}

impl Target {
    fn place(&self, agent: &NewAgent) -> AgentPlace {
        let bundle = &agent.bundle;
        AgentPlace::beside(&self.site, &bundle.folder, bundle.agent_id).unwrap()
    }

    /// Where the agent's files are on this computer.
    fn folder(&self, agent: &NewAgent) -> PathBuf {
        Path::new(&self.files).join(&agent.bundle.folder)
    }

    /// Beside the website's own folder.
    fn outside(&self, agent: &NewAgent) -> PathBuf {
        let name = format!("{}-private", agent.bundle.folder);
        Path::new(&self.files).parent().unwrap().join(name)
    }

    /// Does what the user does with the ZIP file. PHP runs as another user,
    /// and `writable` says whether it may save files here.
    fn unpack(&self, agent: &NewAgent, writable: bool) {
        let zip = Cursor::new(agent_zip(&agent.bundle).unwrap());
        zip::ZipArchive::new(zip)
            .unwrap()
            .extract(&self.files)
            .unwrap();
        let folder = self.folder(agent);
        for path in [folder.join("src"), folder] {
            open_up(&path, writable);
        }
    }
}

fn open_up(folder: &Path, writable: bool) {
    let mode = if writable { "777" } else { "755" };
    let done = Command::new("chmod").arg(mode).arg(folder).status();
    assert!(done.unwrap().success());
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_takes_a_site_from_no_agent_to_paired_and_back() {
    let mut running = tokio::task::JoinSet::new();
    for target in targets() {
        running.spawn(async move { pair_and_remove(&target).await });
    }
    running.join_all().await;
}

async fn pair_and_remove(target: &Target) {
    let (name, client) = (&target.name, &target.client);
    let agent = new_agent(OffsetDateTime::now_utc()).unwrap();
    let (place, signer) = (target.place(&agent), TestSigner(seed(&agent)));
    assert!(client.is_gone(&place, &context()).await.unwrap(), "{name}");
    target.unpack(&agent, true);
    assert!(!client.is_gone(&place, &context()).await.unwrap(), "{name}");

    // A stranger who has the files can't pair, and leaves nothing behind.
    let stranger = client
        .begin_pairing(&place, &TestSigner(app_key()), &context())
        .await;
    assert_eq!(stranger.unwrap_err().code, ErrorCode::RequestRejected);
    let inside = target.folder(&agent).join("state");
    let outside = target.outside(&agent);
    assert!(!inside.exists() && !outside.exists(), "{name}");

    let found = client
        .begin_pairing(&place, &signer, &context())
        .await
        .unwrap();
    let known = Reader::new(target, "").open().await;
    let known = known.identify(&context()).await.unwrap();
    assert_eq!(found.identity.home_url, known.home_url);
    assert_eq!(found.identity.database_hash, known.database_hash);
    assert_eq!(found.identity.agent_id, Some(agent.bundle.agent_id));
    assert_eq!(found.name, "Test");
    // Nginx's sites have a private place, and Apache's don't.
    let is_outside = name.starts_with("nginx");
    assert_eq!(
        (inside.exists(), outside.exists()),
        (!is_outside, is_outside)
    );

    // The user hasn't agreed yet.
    let reader = Reader::of(target, &agent, found.settings.clone());
    let opened = reader
        .adapter
        .open(&reader.profile, reader.keys.clone(), &context())
        .await;
    assert_eq!(opened.err().unwrap().code, ErrorCode::NotGranted, "{name}");

    // Asking again changes nothing, and neither does agreeing twice.
    let again = client
        .begin_pairing(&place, &signer, &context())
        .await
        .unwrap();
    assert_eq!(again.settings, found.settings, "{name}");
    for _ in 0..2 {
        client
            .confirm_pairing(&found.settings, &signer, &context())
            .await
            .unwrap();
    }
    let late = client.begin_pairing(&place, &signer, &context()).await;
    let late = late.unwrap_err();
    assert_eq!(late.code, ErrorCode::NotGranted, "{name}");
    assert!(late.message.contains("already"), "{name}: {late}");

    let session = reader.open().await;
    let list = read_as::<PluginsList>(session.as_ref()).await.unwrap();
    assert!(!list.plugins.is_empty(), "{name}");

    let gone = client
        .revoke(&found.settings, &signer, &context())
        .await
        .unwrap();
    assert!(gone, "{name}");
    assert!(
        !target.folder(&agent).exists() && !outside.exists(),
        "{name}"
    );
    assert!(client.is_gone(&place, &context()).await.unwrap(), "{name}");
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_refuses_an_agent_that_is_late_locked_or_revoked() {
    let mut running = tokio::task::JoinSet::new();
    for target in targets() {
        if target.name.ends_with("8.3") {
            running.spawn(async move { awkward_agents(&target).await });
        }
    }
    assert_eq!(running.join_all().await.len(), 2);
}

async fn awkward_agents(target: &Target) {
    let (name, client) = (&target.name, &target.client);
    let now = OffsetDateTime::now_utc();

    let late = new_agent(now - Duration::from_secs(86_500)).unwrap();
    target.unpack(&late, true);
    let begun = client
        .begin_pairing(&target.place(&late), &TestSigner(seed(&late)), &context())
        .await;
    let error = begun.unwrap_err();
    assert_eq!(error.code, ErrorCode::RequestRejected, "{name}");
    assert!(error.message.contains("a day old"), "{name}: {error}");

    // PHP can't write to the agent's folder.
    let locked = new_agent(now).unwrap();
    target.unpack(&locked, false);
    let (place, signer) = (target.place(&locked), TestSigner(seed(&locked)));
    let begun = client.begin_pairing(&place, &signer, &context()).await;
    let settings = if name.starts_with("nginx") {
        // It has its private place outside.
        begun.unwrap().settings
    } else {
        let error = begun.unwrap_err();
        assert_eq!(error.code, ErrorCode::FilesystemError, "{name}");
        // Only for who has the key.
        let stranger = client
            .begin_pairing(&place, &TestSigner(app_key()), &context())
            .await;
        assert_eq!(stranger.unwrap_err().code, ErrorCode::RequestRejected);
        open_up(&target.folder(&locked), true);
        let found = client.begin_pairing(&place, &signer, &context()).await;
        open_up(&target.folder(&locked), false);
        found.unwrap().settings
    };
    client
        .confirm_pairing(&settings, &signer, &context())
        .await
        .unwrap();

    // It can't delete itself, and still never answers again.
    let gone = client.revoke(&settings, &signer, &context()).await.unwrap();
    assert!(!gone, "{name}");
    assert!(!client.is_gone(&place, &context()).await.unwrap(), "{name}");
    for _ in 0..2 {
        let error = client.begin_pairing(&place, &signer, &context()).await;
        assert_eq!(error.unwrap_err().code, ErrorCode::RequestRejected);
        let error = client.revoke(&settings, &signer, &context()).await;
        assert_eq!(error.unwrap_err().code, ErrorCode::RequestRejected);
    }
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_waits_for_the_user_when_the_site_is_another_one() {
    let places = env::var("WPKEEP_AGENT_PROBLEMS").unwrap();
    for target in targets() {
        if !places.split_whitespace().any(|place| place == target.name) {
            continue;
        }
        for site in ["/moved", "/copied"] {
            let reader = Reader::new(&target, site);
            let session = reader.open().await;
            let session = session.as_ref();
            for operation in [PluginsList::ID, SystemInfo::ID, SiteCheck::ID] {
                let error = session.run(&operation, json!({}), &context()).await;
                assert_eq!(error.unwrap_err().code, ErrorCode::IdentityMismatch);
            }
            let found = session.identify(&context()).await.unwrap();
            let accepted = target
                .client
                .accept_site(&reader.profile.settings, &TestSigner(app_key()), &context())
                .await
                .unwrap();
            assert_eq!(accepted, found);
            read_as::<PluginsList>(session).await.unwrap();
        }
    }
}

/// Logs in to the server that has all of the test sites.
async fn ssh(user: &str, folder: &str) -> Box<dyn AdapterSession> {
    let address: std::net::SocketAddr = env::var("WPKEEP_AGENT_SSH").unwrap().parse().unwrap();
    let logins = Arc::new(FakeAuthentication::default());
    let host_keys = Arc::new(HostKeys::new(Arc::new(FakeStore::default())));
    let site_id = SiteId::random();
    let key = include_bytes!("../../wpkeep-ssh/tests/keys/ed25519").to_vec();
    let key = wpkeep_ssh::unlock_key(&SecretBytes::new(key), None).unwrap();
    let key = str::from_utf8(key.expose()).unwrap();
    let settings = [
        ("host", address.ip().to_string()),
        ("port", address.port().to_string()),
        ("user", user.to_owned()),
        ("path", folder.to_owned()),
    ];
    let profile = ConnectionProfile {
        id: ProfileId::random(),
        site_id,
        kind: AdapterKind::SSH,
        enabled: true,
        credential: Some(logins.add_kind(site_id, CredentialKind::SshPrivateKey, key)),
        settings: settings
            .map(|(name, value)| (name.to_owned(), value))
            .into(),
        state: ProfileState::Unverified,
        last_error: None,
        last_checked_at: None,
    };
    let adapter = SshAdapter::new(host_keys.clone());
    let first = adapter.open(&profile, logins.clone(), &context()).await;
    assert_eq!(first.err().unwrap().code, ErrorCode::HostKeyUnknown);
    let server = ServerAddress::new(&address.ip().to_string(), address.port()).unwrap();
    let shown = host_keys.waiting(&server).unwrap().fingerprint;
    host_keys.accept(&server, &shown).await.unwrap();
    adapter.open(&profile, logins, &context()).await.unwrap()
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_gets_and_loses_an_agent_over_ssh() {
    for target in targets() {
        if !["nginx/8.5", "apache/8.1"].contains(&target.name.as_str()) {
            continue;
        }
        for user in ["www-data", "root"] {
            over_ssh(&target, user).await;
        }
    }
}

async fn over_ssh(target: &Target, user: &str) {
    let client = &target.client;
    let session = ssh(user, &format!("/files/{}", target.name)).await;
    let installer = session.installer().unwrap();
    let agent = new_agent(OffsetDateTime::now_utc()).unwrap();
    let (place, signer) = (target.place(&agent), TestSigner(seed(&agent)));

    let receipt = installer.install(&agent.bundle, &context()).await.unwrap();
    let hashes = agent
        .bundle
        .files
        .iter()
        .map(|(file, content)| (file.clone(), hash(content)))
        .collect();
    let verified = installer.verify(&receipt, &context()).await.unwrap();
    assert_eq!(verified, Verification::Hashes(hashes), "{user}");
    // One that is there already stays as it is.
    let twice = installer.install(&agent.bundle, &context()).await;
    let twice = twice.unwrap_err();
    assert_eq!(
        (twice.code, twice.effect),
        (ErrorCode::FilesystemError, Effect::None)
    );

    let found = client
        .begin_pairing(&place, &signer, &context())
        .await
        .unwrap();
    client
        .confirm_pairing(&found.settings, &signer, &context())
        .await
        .unwrap();
    let reader = Reader::of(target, &agent, found.settings.clone())
        .open()
        .await;
    read_as::<SystemInfo>(reader.as_ref()).await.unwrap();

    if user == "root" {
        let gone = client.revoke(&found.settings, &signer, &context()).await;
        assert!(gone.unwrap());
    }
    // Without the first step it works too, for an agent that is broken.
    installer.uninstall(&receipt, &context()).await.unwrap();
    installer.uninstall(&receipt, &context()).await.unwrap();
    assert!(!target.folder(&agent).exists());
    assert!(!target.outside(&agent).exists());
    assert!(client.is_gone(&place, &context()).await.unwrap());
}
