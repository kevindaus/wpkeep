//! Tests against the agent on real web servers. They only run through
//! `tests/server/run.sh`.

use std::{collections::BTreeMap, env, fs, sync::Arc, time::Duration};

use reqwest::Certificate;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::time::Instant;
use wpkeep_core::{
    contracts::{
        Adapter, AdapterKind, AdapterSession, AgentId, CapabilityState, ConnectionProfile,
        CredentialRef, ErrorCode, IdentityStrength, Operation, OperationId, ProfileId,
        ProfileState, Result, RunContext, RunId, SiteId,
    },
    operations::{
        PhpSource, PluginsList, PluginsListOutput, PluginsUpdate, SiteCheck, SiteCheckOutput,
        SystemInfo, SystemInfoOutput, ThemeState, ThemesList, ThemesListOutput,
    },
};
use wpkeep_testkit::{AdapterUnderTest, SECRET_MARKER, broken_adapter_rules};

use crate::{
    AgentAdapter, AgentAddress, AgentClient, Call,
    answer::read,
    client::{Sent, body},
    signing::encode,
    support::{TestKeys, TestSigner, app_key, own_key, vectors},
};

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
    AgentAddress::new(&format!("{site}/agent/agent.php"), agent, &key).unwrap()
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
        Sent::new(&self.address, &TestSigner(app_key()), body, timestamp)
            .await
            .unwrap()
    }

    /// The agent must say nothing at all, except no.
    async fn refuses(&self, to: &AgentAddress, sent: &Sent, why: &str) {
        let received = self.client.deliver(to, sent).await.unwrap();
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
        fs::read_to_string(format!("{}/agent/state/log.php", self.files)).unwrap()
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
    let sent = Sent::new(address, &TestSigner(own_key()), body, now())
        .await
        .unwrap();
    target.refuses(address, &sent, "signature").await;

    // Signed for another path on the same site.
    let elsewhere = AgentAddress::new(
        &format!("{}/agent/other/agent.php", target.site),
        vectors().agent,
        own_key().verifying_key().as_bytes(),
    )
    .unwrap();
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
            let received = client.deliver(&address, &sent).await.unwrap();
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
        "state/log.php",
        "state/rate.php",
        "src/Agent.php",
    ] {
        let answer = target
            .client
            .get(&format!("{}/agent/{file}", target.site))
            .await;
        assert!(
            answer.body.is_empty() || answer.status == 403,
            "{} {file}",
            target.name
        );
        assert!(!String::from_utf8_lossy(&answer.body).contains(&vectors().agent.to_string()));
    }
    let visited = target
        .client
        .get(&format!("{}/agent/agent.php", target.site))
        .await;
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
}
