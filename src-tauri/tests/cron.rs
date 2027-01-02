//! Runs scheduled tasks on websites that answer in every way a real one might.
#![allow(clippy::unwrap_used)]

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use wpkeep::{
    cron::Cron,
    views::{CronState, CronView},
};
use wpkeep_core::{
    connections::{ConnectionManager, Services, SiteDetails},
    contracts::{Environment, ErrorCode, Operation, SiteId},
    operations::{CronRun, CronStatusOutput, Dispatcher, Registry},
};
use wpkeep_testkit::{FakeAuthentication, FakeStore};

const EMPTY: &str = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
/// Never answers.
const SILENT: &str = "";

/// A website with one answer. Keeps the first line of each request.
async fn website(answer: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let requests = asked.clone();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 2048];
            let size = stream.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..size]).to_lowercase();
            assert!(request.contains("user-agent: wpkeep/"), "{request}");
            assert!(!request.contains("cookie"), "{request}");
            let line = request.lines().next().unwrap_or_default().to_owned();
            let is_cron = line.contains("/wp-cron.php");
            requests.lock().unwrap().push(line);
            if answer == SILENT {
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(20)).await;
                    drop(stream);
                });
                continue;
            }
            // Where a redirect leads to.
            let text = if is_cron { answer } else { EMPTY };
            let _ = stream.write_all(text.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });
    (address, asked)
}

struct World {
    cron: Cron,
    dispatcher: Arc<Dispatcher>,
    connections: Arc<ConnectionManager>,
    site: SiteId,
}

impl World {
    async fn new(address: &str, environment: Environment) -> Self {
        let credentials = Arc::new(FakeAuthentication::default());
        let store = Arc::new(FakeStore::default());
        let connections = Arc::new(
            ConnectionManager::load(Services {
                store: store.clone(),
                credentials: credentials.clone(),
                authentication: credentials,
                adapters: Vec::new(),
            })
            .await
            .unwrap(),
        );
        let dispatcher = Arc::new(Dispatcher::new(
            connections.clone(),
            Registry::standard().unwrap(),
            store,
        ));
        let site = connections
            .add_site(SiteDetails {
                name: "Bakery".to_owned(),
                url: address.to_owned(),
                environment,
                linked_site: None,
                category: None,
                tags: Vec::new(),
            })
            .await
            .unwrap()
            .id;
        let limit = Duration::from_secs(1);
        Self {
            cron: Cron::waiting(connections.clone(), dispatcher.clone(), limit),
            dispatcher,
            connections,
            site,
        }
    }
}

async fn asked(answer: &'static str) -> CronView {
    let world = World::new(&website(answer).await.0, Environment::Staging).await;
    let view = world.cron.run(world.site, None).await.unwrap();
    assert_eq!(world.cron.last(world.site).as_ref(), Some(&view));
    view
}

#[tokio::test(flavor = "multi_thread")]
async fn each_answer_means_something() {
    use CronState::{Asked, Failed, Working};
    let cases = [
        (EMPTY, Asked, ""),
        (
            // Plugins can print while they start.
            "HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nNotice!",
            Asked,
            "",
        ),
        (SILENT, Working, ""),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 26\r\n\r\n<!DOCTYPE html><html>Hello",
            Failed,
            "wp-cron.php",
        ),
        (
            "HTTP/1.1 302 Found\r\nLocation: /\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            Failed,
            "wp-cron.php",
        ),
        (
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            Failed,
            "wp-cron.php",
        ),
        (
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n",
            Failed,
            "403",
        ),
        (
            "HTTP/1.1 500 Oops\r\nContent-Length: 0\r\n\r\n",
            Failed,
            "crashed",
        ),
    ];
    for (answer, state, problem) in cases {
        let view = asked(answer).await;
        assert_eq!(view.state, state, "{answer}");
        let said = view.problem.unwrap_or_default();
        assert!(said.contains(problem), "{answer}: {said}");
        assert_eq!(said.is_empty(), problem.is_empty(), "{answer}: {said}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_site_is_asked_where_wordpress_is() {
    let (address, requests) = website(EMPTY).await;
    let world = World::new(&address, Environment::Staging).await;
    world.cron.run(world.site, None).await.unwrap();
    let status = |address: String| CronStatusOutput {
        disabled: None,
        address: Some(address),
        scheduled: 0,
        overdue: 0,
        overdue_tasks: Vec::new(),
        next_at: None,
    };
    world
        .cron
        .learn(world.site, &status(format!("{address}/50%25's")));
    world.cron.run(world.site, None).await.unwrap();
    assert_eq!(
        *requests.lock().unwrap(),
        [
            "get /wp-cron.php?doing_wp_cron http/1.1",
            "get /50%25's/wp-cron.php?doing_wp_cron http/1.1",
        ]
    );
    // Cron needs a mark before a percent sign, and the shell ends at a quote.
    assert_eq!(
        world.cron.server_line(world.site).unwrap(),
        format!(
            "*/5 * * * * curl -fsS -o /dev/null '{address}/50\\%25\\%27s/wp-cron.php?doing_wp_cron'"
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_site_is_asked_only_after_the_user_agrees() {
    let (address, requests) = website(EMPTY).await;
    let world = World::new(&address, Environment::Production).await;
    let refused = world.cron.run(world.site, None).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::ConfirmationRequired);
    assert_eq!(world.cron.last(world.site), None);
    assert!(requests.lock().unwrap().is_empty());

    let token = world
        .dispatcher
        .confirm(world.site, &CronRun::ID, json!({}))
        .unwrap();
    world.cron.run(world.site, Some(&token)).await.unwrap();
    assert_eq!(requests.lock().unwrap().len(), 1);

    world
        .connections
        .set_paused(world.site, true)
        .await
        .unwrap();
    let paused = world.cron.run(world.site, None).await.unwrap_err();
    assert_eq!(paused.code, ErrorCode::PolicyBlocked);
}
