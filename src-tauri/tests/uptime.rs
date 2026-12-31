//! Checks websites that answer in every way a real one might.
// Post-quantum encryption makes no difference to a pretend website.
#![allow(clippy::unwrap_used, deprecated)]

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
};
use wpkeep::{
    uptime::{Pace, Uptime},
    views::{UptimeState, UptimeView},
};
use wpkeep_core::{
    connections::{ConnectionManager, Services, SiteDetails},
    contracts::{Environment, SiteId},
};
use wpkeep_testkit::{FakeAuthentication, FakeStore};

const PAGE: &str = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nHello";
const ERROR: &str = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 5\r\n\r\nSorry";

/// A website that gives these answers in turn, and then the last one again.
struct Website {
    address: String,
    asked: Arc<AtomicUsize>,
}

async fn website(answers: impl IntoIterator<Item = &'static str>) -> Website {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let (answers, count) = (answers.into_iter().collect::<Vec<_>>(), asked.clone());
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let turn = count.fetch_add(1, Ordering::SeqCst);
            answer(stream, answers[turn.min(answers.len() - 1)]).await;
        }
    });
    Website { address, asked }
}

/// Like a site whose page cache still has the page from before.
async fn cached_website() -> Website {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            let size = stream.read(&mut request).await.unwrap();
            let is_new = String::from_utf8_lossy(&request[..size]).contains("?wpkeep-check=");
            let text = if is_new { ERROR } else { PAGE };
            stream.write_all(text.as_bytes()).await.unwrap();
        }
    });
    let asked = Arc::default();
    Website { address, asked }
}

async fn answer(mut stream: impl AsyncRead + AsyncWrite + Unpin, text: &str) {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        let mut part = [0; 1024];
        match stream.read(&mut part).await {
            Ok(size) if size > 0 => request.extend_from_slice(&part[..size]),
            _ => return,
        }
    }
    let request = String::from_utf8(request).unwrap().to_lowercase();
    assert!(request.contains("user-agent: wpkeep/"), "{request}");
    assert!(!request.contains("cookie"), "{request}");
    let _ = stream.write_all(text.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// An address where nothing answers.
async fn nowhere() -> String {
    let address: SocketAddr = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap()
    };
    format!("http://{address}")
}

struct Checks {
    connections: Arc<ConnectionManager>,
    uptime: Arc<Uptime>,
}

impl Checks {
    async fn new(always_up: String) -> Self {
        let credentials = Arc::new(FakeAuthentication::default());
        let connections = Arc::new(
            ConnectionManager::load(Services {
                store: Arc::new(FakeStore::default()),
                credentials: credentials.clone(),
                authentication: credentials,
                adapters: Vec::new(),
            })
            .await
            .unwrap(),
        );
        let pace = Pace {
            every: Duration::from_secs(2),
            again_after: Duration::from_millis(100),
            after_change: Duration::ZERO,
            longest_answer: Duration::from_secs(2),
            always_up,
        };
        let uptime = Arc::new(Uptime::new(connections.clone(), pace));
        Self {
            connections,
            uptime,
        }
    }

    async fn add(&self, address: &str) -> SiteId {
        let details = details(address);
        self.connections.add_site(details).await.unwrap().id
    }

    fn view(&self, site: SiteId) -> Option<UptimeView> {
        let list = self.uptime.list();
        list.into_iter().find(|view| view.site == site)
    }

    /// The first result of the running checks that `wanted` accepts.
    async fn wait(&self, site: SiteId, wanted: impl Fn(&UptimeView) -> bool) -> UptimeView {
        let search = async {
            loop {
                if let Some(view) = self.view(site).filter(&wanted) {
                    return view;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), search)
            .await
            .unwrap()
    }
}

fn details(address: &str) -> SiteDetails {
    SiteDetails {
        name: "Bakery".to_owned(),
        url: address.to_owned(),
        environment: Environment::Production,
        linked_site: None,
        category: None,
        tags: Vec::new(),
    }
}

/// What one check says about a site with this answer.
async fn judged(answer: &'static str) -> (UptimeState, String) {
    let checks = Checks::new(website([PAGE]).await.address).await;
    let site = checks.add(&website([answer]).await.address).await;
    checks.uptime.check_now(site).await.unwrap();
    let view = checks.view(site).unwrap();
    (view.state, view.problem.unwrap_or_default())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_seen_behind_a_page_cache() {
    let checks = Checks::new(website([PAGE]).await.address).await;
    let site = checks.add(&cached_website().await.address).await;
    checks.uptime.check_now(site).await.unwrap();
    assert_eq!(checks.view(site).unwrap().state, UptimeState::Up);
    let seen = checks.uptime.check_change(site).await.unwrap().unwrap();
    assert_eq!(seen.state, UptimeState::Down);
    assert_eq!(checks.view(site).unwrap().state, UptimeState::Down);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_answer_means_something() {
    use UptimeState::{Down, Unclear, Up};
    let cases = [
        (PAGE, Up, ""),
        (ERROR, Down, "500"),
        (
            "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n",
            Down,
            "maintenance",
        ),
        (
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            Down,
            "wasn't found",
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
            Down,
            "blank",
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\nHel",
            Down,
            "halfway",
        ),
        (
            "HTTP/1.1 302 Found\r\nLocation: /\r\nContent-Length: 0\r\n\r\n",
            Down,
            "circle",
        ),
        ("not a website", Down, "can't be reached"),
        (
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n",
            Unclear,
            "403",
        ),
        (
            "HTTP/1.1 429 Slow Down\r\nContent-Length: 0\r\n\r\n",
            Unclear,
            "too often",
        ),
        (
            "HTTP/1.1 401 Who\r\nContent-Length: 0\r\n\r\n",
            Unclear,
            "password",
        ),
        // A firewall can use the number of a broken site.
        (
            "HTTP/1.1 503 Busy\r\ncf-mitigated: challenge\r\nContent-Length: 0\r\n\r\n",
            Unclear,
            "firewall",
        ),
    ];
    for (answer, state, words) in cases {
        let (found, problem) = judged(answer).await;
        assert_eq!(found, state, "{answer} {problem}");
        assert!(problem.contains(words), "{answer} {problem}");
        assert_eq!(problem.is_empty(), state == Up);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_site_that_lost_its_database_is_down() {
    let checks = Checks::new(website([PAGE]).await.address).await;
    let setup =
        "HTTP/1.1 302 Found\r\nLocation: /blog/wp-admin/install.php\r\nContent-Length: 0\r\n\r\n";
    let site = checks.add(&website([setup, PAGE]).await.address).await;
    checks.uptime.check_now(site).await.unwrap();
    let view = checks.view(site).unwrap();
    assert_eq!(view.state, UptimeState::Down);
    assert!(view.problem.unwrap().contains("installed"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_certificate_counts_as_down() {
    use tokio_rustls::{TlsAcceptor, rustls};
    // The client sets the same one.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let own = rcgen::generate_simple_self_signed(["localhost".to_owned()]).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::try_from(own.signing_key.serialize_der()).unwrap();
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![own.cert.der().clone()], key)
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            if let Ok(stream) = acceptor.accept(stream).await {
                answer(stream, PAGE).await;
            }
        }
    });

    let checks = Checks::new(website([PAGE]).await.address).await;
    let site = checks.add(&format!("https://localhost:{port}")).await;
    checks.uptime.check_now(site).await.unwrap();
    let view = checks.view(site).unwrap();
    assert_eq!(view.state, UptimeState::Down);
    let problem = view.problem.unwrap();
    assert!(problem.contains("certificate"), "{problem}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_answer_only_means_down_while_the_computer_is_online() {
    for (always_up, state) in [
        (website([PAGE]).await.address, UptimeState::Down),
        (nowhere().await, UptimeState::Unclear),
    ] {
        let checks = Checks::new(always_up).await;
        let site = checks.add(&nowhere().await).await;
        checks.uptime.check_now(site).await.unwrap();
        assert_eq!(checks.view(site).unwrap().state, state);
    }

    // It accepts the visitor and says nothing.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let checks = Checks::new(website([PAGE]).await.address).await;
    let silent = format!("http://{}", listener.local_addr().unwrap());
    let site = checks.add(&silent).await;
    checks.uptime.check_now(site).await.unwrap();
    let problem = checks.view(site).unwrap().problem.unwrap();
    assert!(problem.contains("too long"), "{problem}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_failure_is_not_reported() {
    let checks = Checks::new(website([PAGE]).await.address).await;
    let short = checks.add(&website([ERROR, PAGE]).await.address).await;
    let long = website([ERROR, ERROR, ERROR, PAGE]).await;
    let broken = checks.add(&long.address).await;
    tokio::spawn(checks.uptime.clone().keep_checking());

    let any = |_: &UptimeView| true;
    assert_eq!(checks.wait(short, any).await.state, UptimeState::Up);
    let first = checks.wait(broken, any).await;
    assert_eq!(first.state, UptimeState::Down);
    assert_eq!(long.asked.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn remembers_since_when() {
    let checks = Checks::new(website([PAGE]).await.address).await;
    let site = website([ERROR, ERROR, PAGE]).await;
    let site = checks.add(&site.address).await;
    let mut views = Vec::new();
    for _ in 0..3 {
        checks.uptime.check_now(site).await.unwrap();
        views.push(checks.view(site).unwrap());
    }
    assert_eq!(views[0].since, views[1].since);
    assert!(views[0].checked_at < views[1].checked_at);
    assert_eq!(views[2].state, UptimeState::Up);
    assert_eq!(views[2].since, views[2].checked_at);
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_again_only_when_it_is_time_and_leaves_paused_sites_alone() {
    let checks = Checks::new(website([PAGE]).await.address).await;
    let paused = website([PAGE]).await;
    let paused_site = checks.add(&paused.address).await;
    checks
        .connections
        .set_paused(paused_site, true)
        .await
        .unwrap();
    let website = website([PAGE]).await;
    let site = checks.add(&website.address).await;
    tokio::spawn(checks.uptime.clone().keep_checking());

    let first = checks.wait(site, |_| true).await;
    // Something happens to a site, long before the next check.
    checks
        .connections
        .set_paused(paused_site, true)
        .await
        .unwrap();
    checks.connections.disconnect(site);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(website.asked.load(Ordering::SeqCst), 1);

    // Then it is time, and a change makes WPKeep look.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    checks.add("https://192.0.2.1").await;
    checks
        .wait(site, |view| view.checked_at > first.checked_at)
        .await;
    assert_eq!(website.asked.load(Ordering::SeqCst), 2);
    assert_eq!(paused.asked.load(Ordering::SeqCst), 0);
    assert_eq!(checks.view(paused_site), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_site_that_moved_starts_again() {
    let checks = Checks::new(website([PAGE]).await.address).await;
    let site = checks.add(&website([ERROR]).await.address).await;
    checks.uptime.check_now(site).await.unwrap();
    let moved = website([PAGE]).await;
    checks
        .connections
        .update_site(site, details(&moved.address))
        .await
        .unwrap();
    assert_eq!(checks.view(site), None);
    checks.uptime.check_now(site).await.unwrap();
    assert_eq!(checks.view(site).unwrap().state, UptimeState::Up);

    checks.connections.remove_site(site).await.unwrap();
    assert_eq!(checks.uptime.list(), []);
    assert!(checks.uptime.check_now(site).await.is_err());
}
