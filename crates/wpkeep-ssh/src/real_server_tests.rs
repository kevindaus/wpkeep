//! Tests against OpenSSH and WordPress in a container. They only run through
//! `tests/server/run.sh`.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::json;
use wpkeep_core::{
    connections::{ConnectionManager, HostKeys, Services, SiteDetails},
    contracts::{
        Adapter, AdapterKind, AdapterSession, CapabilityState, ConnectionExt, CredentialKind,
        Environment, ErrorCode, ExecuteOptions, IdentityStrength, KeySetup, Operation, Result,
        RunContext, SecretBytes, WpKeepError,
    },
    operations::{
        Dispatcher, NoInput, PhpSource, PluginsList, PluginsListOutput, Registry, SystemInfo,
        SystemInfoOutput, ThemeState, ThemesList, ThemesListOutput,
    },
};
use wpkeep_testkit::{AdapterUnderTest, FakeAuthentication, FakeStore, broken_adapter_rules};

use crate::{
    SshAdapter, SshConnection, SshSettings,
    command::Command,
    support::{Client, context, key_file, password},
    unlock_key,
};

const LIMIT: Duration = Duration::from_secs(60);
const TRICKY: &str = "/home/site/it's $(touch $HOME/injected) a site";
const NETWORK: &str = "/home/other/www";
const SLOW: &str = "/home/site/slow";

async fn client(user: &str, folder: &str) -> Client {
    let mut client = Client::new(address("WPKEEP_TEST_SERVER"));
    client.use_key("ed25519");
    client.accept_server().await;
    set(&mut client, "user", user);
    set(&mut client, "path", folder);
    client
}

fn address(name: &str) -> std::net::SocketAddr {
    std::env::var(name).unwrap().parse().unwrap()
}

fn set(client: &mut Client, name: &str, value: &str) {
    client.profile.settings.insert(name.into(), value.into());
}

async fn open(client: &Client) -> Result<Box<dyn AdapterSession>> {
    SshAdapter::new(client.host_keys.clone())
        .open(&client.profile, client.logins.clone(), &context(LIMIT))
        .await
}

async fn plugins(session: &dyn AdapterSession, context: &RunContext) -> Result<PluginsListOutput> {
    let value = session.run(&PluginsList::ID, json!({}), context).await?;
    Ok(serde_json::from_value(value).unwrap())
}

async fn identify_error(client: &Client) -> WpKeepError {
    let session = open(client).await.unwrap();
    let error = session.identify(&context(LIMIT)).await.unwrap_err();
    assert!(!error.message.contains(password().as_str()));
    error
}

/// What `program` prints on the server, run by root.
async fn as_root(program: Command) -> String {
    let root = client("root", TRICKY).await;
    let connection: SshConnection = root.open().await.unwrap();
    let output = connection.run(&program, &context(LIMIT)).await.unwrap();
    String::from_utf8(output.stdout).unwrap()
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_follows_every_adapter_rule() {
    for user in ["site", "root"] {
        let mut client = client(user, TRICKY).await;
        let right = client.profile.clone();
        client.use_password("wpkeep-fake-secret-wrong");
        let wrong_credential = client.profile.credential.unwrap();
        let test = AdapterUnderTest {
            adapter: Arc::new(SshAdapter::new(client.host_keys.clone())),
            profile: right,
            authentication: client.logins.clone(),
            wrong_credential,
            read: PluginsList::ID,
            input: json!({}),
        };
        assert_eq!(broken_adapter_rules(&test).await, Vec::<String>::new());
    }
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_shows_a_site_as_it_is() {
    for user in ["site", "root"] {
        let session = open(&client(user, TRICKY).await).await.unwrap();
        let context = context(LIMIT);

        let identity = session.identify(&context).await.unwrap();
        assert_eq!(identity.home_url, "https://tricky.test");
        assert_eq!(identity.strength, IdentityStrength::Verified);
        assert_eq!(identity.database_hash.unwrap().len(), 64);

        let info = session.run(&SystemInfo::ID, json!({}), &context).await;
        let info: SystemInfoOutput = serde_json::from_value(info.unwrap()).unwrap();
        assert_eq!(info.wordpress_version, "7.0");
        assert!(info.php_version.starts_with("8.3.") || info.php_version.starts_with("7.4."));
        assert_eq!(info.php_source, PhpSource::CommandLine);
        assert!(!info.multisite);

        let list = plugins(session.as_ref(), &context).await.unwrap().plugins;
        let noisy = list.iter().find(|p| p.file == "noisy/noisy.php").unwrap();
        assert_eq!(noisy.name, "Noisy, \"the\" <b>[one]</b>");
        assert!(noisy.active);
        assert!(list.iter().any(|plugin| !plugin.active));
        assert!(list.iter().all(|plugin| plugin.name != "Always on"));

        let list = session.run(&ThemesList::ID, json!({}), &context).await;
        let list: ThemesListOutput = serde_json::from_value(list.unwrap()).unwrap();
        let states = |state| list.themes.iter().filter(move |theme| theme.state == state);
        let active: Vec<_> = states(ThemeState::Active).collect();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].folder, "noisy-child");
        assert_eq!(active[0].name, "Noisy \"child\" [1]");
        assert_eq!(active[0].version, "1.5");
        assert_eq!(states(ThemeState::Parent).count(), 1);
    }

    let traces = Command::tool("find")
        .option("/home/site")
        .option("/root")
        .option("-maxdepth")
        .option("2")
        .option("(")
        .option("-name")
        .option("empty")
        .option("-o")
        .option("-name")
        .option("trapped")
        .option("-o")
        .option("-name")
        .option("injected")
        .option(")");
    // The empty folder shows that the search itself works.
    assert_eq!(as_root(traces).await, "/home/site/empty\n");
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_recognizes_a_network() {
    let session = open(&client("root", NETWORK).await).await.unwrap();
    let context = context(LIMIT);
    let info = session.run(&SystemInfo::ID, json!({}), &context).await;
    assert_eq!(info.unwrap()["multisite"], true);
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_problems_are_told_apart() {
    for (user, folder, code) in [
        ("site", "/home/site/empty", ErrorCode::InvalidInput),
        ("root", "/home/site/empty", ErrorCode::InvalidInput),
        ("site", "/home/site/missing", ErrorCode::InvalidInput),
        ("site", NETWORK, ErrorCode::PermissionDenied),
        ("root", "/srv/roots", ErrorCode::PermissionDenied),
        ("site", "/home/site/broken", ErrorCode::WordpressError),
        ("root", "/home/site/broken", ErrorCode::WordpressError),
    ] {
        let error = identify_error(&client(user, folder).await).await;
        assert_eq!(error.code, code, "{user} {folder}: {}", error.message);
    }

    for wp_cli in ["/opt/nothing", "/opt/old/wp", "/etc/passwd"] {
        for user in ["site", "root"] {
            let mut client = client(user, TRICKY).await;
            set(&mut client, "wp_cli", wp_cli);
            let error = identify_error(&client).await;
            assert_eq!(error.code, ErrorCode::Unsupported, "{user} {wp_cli}");
        }
    }

    let mut transfer_only = client("files", TRICKY).await;
    transfer_only.use_password(&password());
    let start = Instant::now();
    let error = identify_error(&transfer_only).await;
    assert_eq!(error.code, ErrorCode::Unsupported);
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_probe_explains_a_broken_site() {
    let broken = client("site", "/home/site/broken").await;
    let session = open(&broken).await.unwrap();
    let reports = session.probe(&[PluginsList::ID], &context(LIMIT)).await;
    let reports = reports.unwrap();
    assert_eq!(reports[0].state, CapabilityState::Unavailable);
    assert!(reports[0].reason.is_some());
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_starts_a_site_that_loads_files_by_name() {
    for user in ["site", "root"] {
        let client = client(user, "/home/site/relative").await;
        let session = open(&client).await.unwrap();
        let identity = session.identify(&context(LIMIT)).await.unwrap();
        assert_eq!(identity.home_url, "https://slow.test", "{user}");
        assert!(identity.database_hash.is_some(), "{user}");
    }
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_explains_why_php_stopped() {
    // `identify_error` also checks that the site's password is not shown.
    let error = identify_error(&client("site", "/home/site/crash").await).await;
    assert_eq!(error.code, ErrorCode::WordpressError);
    assert_eq!(
        error.message,
        "WordPress couldn't start on this site. PHP doesn't know the function missing_extension(). A PHP extension may be missing. This happened in wp-content/mu-plugins/slow.php, line 2."
    );
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_stops_a_slow_command() {
    let slow = || {
        Command::tool("pgrep")
            .option("-f")
            .option("home/site/slow.*plugin")
    };
    for user in ["site", "root"] {
        let session = open(&client(user, SLOW).await).await.unwrap();
        session.identify(&context(LIMIT)).await.unwrap();

        // The search finds its own shell too, which has the pattern in it.
        let idle = as_root(slow()).await.lines().count();
        let limited = context(Duration::from_secs(5));
        let (result, running) = tokio::join!(plugins(session.as_ref(), &limited), async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            as_root(slow()).await.lines().count()
        });
        assert_eq!(result.unwrap_err().code, ErrorCode::OperationTimedOut);
        assert!(running > idle, "{user}");
        // The server needs a moment to hear about it. On its own, the command
        // would go on for minutes.
        let stopped = tokio::time::timeout(Duration::from_secs(5), async {
            while as_root(slow()).await.lines().count() > idle {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        });
        assert!(stopped.await.is_ok(), "{user}");
    }
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_that_hangs_up_after_a_wrong_login_is_a_rejection() {
    let mut client = Client::new(address("WPKEEP_TEST_STRICT_SERVER"));
    client.use_password("wpkeep-fake-secret-wrong");
    client.accept_server().await;
    assert_eq!(client.error().await.code, ErrorCode::AuthRejected);
}

/// The same parts that the app puts together, without its window.
#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_works_through_the_whole_app() {
    let store = Arc::new(FakeStore::default());
    let logins = Arc::new(FakeAuthentication::default());
    let host_keys = Arc::new(HostKeys::new(store.clone()));
    let manager = Arc::new(
        ConnectionManager::load(Services {
            store: store.clone(),
            credentials: logins.clone(),
            authentication: logins,
            adapters: vec![Arc::new(SshAdapter::new(host_keys.clone()))],
        })
        .await
        .unwrap(),
    );
    let registry = Registry::standard().unwrap();
    let app = Arc::new(Dispatcher::new(manager.clone(), registry, store));
    let site = manager
        .add_site(SiteDetails {
            name: "Tricky".to_owned(),
            url: "https://tricky.test".to_owned(),
            environment: Environment::Production,
            linked_site: None,
            category: None,
            tags: Vec::new(),
        })
        .await
        .unwrap()
        .id;
    let mut settings = client("root", TRICKY).await.profile.settings;
    let bad = BTreeMap::from([("host".to_owned(), "a".to_owned())]);
    let error = manager.add_profile(site, AdapterKind::SSH, bad).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::InvalidInput);
    let profile = manager
        .add_profile(site, AdapterKind::SSH, settings.clone())
        .await
        .unwrap()
        .id;
    let key = unlock_key(&key_file("ed25519"), None).unwrap();
    manager
        .set_credential(profile, CredentialKind::SshPrivateKey, key)
        .await
        .unwrap();

    let error = manager.test_profile(profile).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::HostKeyUnknown);
    let server = SshSettings::read(&settings).unwrap().server;
    let shown = host_keys.waiting(&server).unwrap();
    host_keys.accept(&server, &shown.fingerprint).await.unwrap();
    manager.test_profile(profile).await.unwrap();
    let log: Vec<_> = manager
        .log(profile)
        .unwrap()
        .into_iter()
        .map(|line| line.text)
        .collect();
    for step in [
        "Logging in as root with a key.",
        "Logged in.",
        "Starting WP-CLI as site, who owns the site's files.",
        "runs with PHP",
        "Connected to https://tricky.test.",
    ] {
        assert!(
            log.iter().any(|line| line.contains(step)),
            "{step}: {log:#?}"
        );
    }

    let connection = app.connection(site).unwrap();
    let info = connection
        .execute::<SystemInfo>(NoInput {}, ExecuteOptions::default())
        .await;
    assert_eq!(info.result.unwrap().wordpress_version, "7.0");
    let list = connection
        .execute::<PluginsList>(NoInput {}, ExecuteOptions::default())
        .await;
    assert!(list.result.unwrap().plugins.len() > 1);

    settings.insert("path".to_owned(), NETWORK.to_owned());
    manager
        .update_profile(profile, settings, true)
        .await
        .unwrap();
    let error = manager.test_profile(profile).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::IdentityMismatch);
    let other = manager.other_site(profile).unwrap();
    assert_eq!(other.known.home_url, "https://tricky.test");
    assert!(other.found.home_url.starts_with("https://network.test"));
    manager
        .accept_other_site(profile, other.finding)
        .await
        .unwrap();
    manager.test_profile(profile).await.unwrap();
}

/// `other` has no key of WPKeep's yet, because each run has a new server.
#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_takes_a_key_in_place_of_the_password() {
    let client = client("other", NETWORK).await;
    let adapter = SshAdapter::new(client.host_keys.clone());
    let key = adapter.new_key().unwrap();
    let set_up = async |password: &str| {
        let setup = KeySetup {
            password: SecretBytes::new(password.as_bytes().to_vec()),
            key: SecretBytes::new(key.expose().to_vec()),
        };
        adapter
            .open_with_new_key(&client.profile, setup, &context(LIMIT))
            .await
    };
    let keys = || async {
        let file = "/home/other/.ssh/authorized_keys";
        as_root(Command::tool("cat").value("", file).unwrap()).await
    };
    let before = keys().await;

    let error = set_up("wpkeep-fake-secret-wrong").await.err().unwrap();
    assert_eq!(error.code, ErrorCode::AuthRejected);
    assert_eq!(keys().await, before);

    // The second time, the key is already there.
    for _ in 0..2 {
        let session = set_up("wpkeep-fake-secret-password").await.unwrap();
        let identity = session.identify(&context(LIMIT)).await.unwrap();
        assert!(identity.home_url.starts_with("https://network.test"));
        session.close().await;
        let after = keys().await;
        let added = after.strip_prefix(&before).unwrap();
        assert!(added.starts_with("no-port-forwarding,"));
        assert!(added.ends_with(" WPKeep\n"));
        assert_eq!(added.lines().count(), 1);
    }
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_explains_when_an_account_takes_no_key() {
    let client = client("files", NETWORK).await;
    let adapter = SshAdapter::new(client.host_keys.clone());
    let setup = KeySetup {
        password: SecretBytes::new(b"wpkeep-fake-secret-password".to_vec()),
        key: adapter.new_key().unwrap(),
    };
    let error = adapter
        .open_with_new_key(&client.profile, setup, &context(LIMIT))
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, ErrorCode::Unsupported);
}
