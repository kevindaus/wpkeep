//! Tests against the agent on real web servers. They only run through
//! `tests/server/run.sh`.

use std::{env, fs};

use reqwest::Certificate;
use serde_json::{Value, json};
use time::OffsetDateTime;
use wpkeep_core::contracts::{AgentId, ErrorCode, OperationId, Result, RunId};

use crate::{
    AgentAddress, AgentClient, Call,
    answer::read,
    client::{Sent, body},
    support::{TestSigner, app_key, own_key, vectors},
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
    assert!(status["phpVersion"].as_str().unwrap().starts_with(version));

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
    // About as large as a request may be.
    let large = Call {
        input: json!({"a": "x".repeat(990_000)}),
        ..call("system.status")
    };
    assert!(target.ask(&large).await.is_ok(), "{name}");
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
