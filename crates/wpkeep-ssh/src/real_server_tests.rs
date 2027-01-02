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
        Adapter, AdapterKind, AdapterSession, BackupId, BackupPart, BackupSink, BackupSource,
        CapabilityState, ConnectionExt, CredentialKind, Effect, Environment, ErrorCode,
        ExecuteOptions, IdentityStrength, KeySetup, Operation, OperationId, Result, RunContext,
        SecretBytes, WpKeepError,
    },
    health::{Check, Finding, Known, examine},
    operations::{
        BackupScope, CronRun, CronRunOutput, CronStatus, CronStatusOutput, Dispatcher, ErrorLog,
        NoInput, PhpSource, PluginsActivate, PluginsDeactivate, PluginsList, PluginsListOutput,
        PluginsPutBack, PluginsUpdate, RESTORE_BEGINS, Registration, Registry, SiteBackup,
        SiteBackupInput, SiteCheck, SiteHealth, SiteHealthOutput, SiteRestore, SiteRestoreInput,
        SystemInfo, SystemInfoOutput, ThemeState, ThemesActivate, ThemesList, ThemesListOutput,
        ThemesPutBack, ThemesUpdate, WordpressUpdate,
    },
};
use wpkeep_infra::{
    BackupAbout, BackupContent, BackupFile, RecoveryCode, check_backup, save_backup_as_zip,
};
use wpkeep_testkit::{AdapterUnderTest, FakeAuthentication, FakeStore, broken_adapter_rules};

use crate::{
    SshAdapter, SshConnection, SshSettings,
    command::Command,
    find_sites,
    support::{Client, context, key_file, password},
    unlock_key,
};

const LIMIT: Duration = Duration::from_secs(60);
/// For a backup or a restore. The app allows hours, and many tests share one
/// computer.
const COPY_LIMIT: Duration = Duration::from_secs(600);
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
async fn real_server_finds_the_site_and_wp_cli() {
    // This account has one site, so nobody has to choose.
    let only = client("other", "").await;
    let session = open(&only).await.unwrap();
    let identity = session.identify(&context(LIMIT)).await.unwrap();
    assert_eq!(identity.home_url, "https://network.test");
    let found = BTreeMap::from([("path".to_owned(), NETWORK.to_owned())]);
    assert_eq!(session.found_settings(), found);

    // A folder that was entered is not looked for, and stays as it is.
    let session = open(&client("site", TRICKY).await).await.unwrap();
    session.identify(&context(LIMIT)).await.unwrap();
    assert!(session.found_settings().is_empty());

    for user in ["site", "root"] {
        let several = client(user, "").await;
        let error = identify_error(&several).await;
        assert_eq!(error.code, ErrorCode::InvalidInput, "{user}");
        let found = find_sites(
            &several.profile,
            several.logins.as_ref(),
            &several.host_keys,
            &context(LIMIT),
        )
        .await
        .unwrap();
        let has = |folder: &str| found.iter().any(|site| site.folder == folder);
        assert!(has(TRICKY) && has(SLOW), "{user}: {found:?}");
        // Only root can look into another account.
        assert_eq!(has(NETWORK), user == "root");
        assert!(!has("/home/site/empty"));
        assert!(
            found
                .iter()
                .all(|site| site.wordpress_version.as_deref() == Some("7.0"))
        );
    }
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_recognizes_a_network() {
    let session = open(&client("root", NETWORK).await).await.unwrap();
    let context = context(LIMIT);
    let info = session.run(&SystemInfo::ID, json!({}), &context).await;
    let info = info.unwrap();
    assert_eq!(info["multisite"], true);
    // A new site has not looked for updates yet.
    assert_eq!(info["wordpress_update"], json!(null));
    assert_eq!(info["wordpress_small_update"], json!(null));
    assert_eq!(info["wordpress_updates_itself"], "small");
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
    // The brackets keep the search from finding its own shells.
    let is_running = async || {
        let search = Command::tool("pgrep")
            .option("-f")
            .option("[h]ome/site/slow.*plugin");
        !as_root(search).await.is_empty()
    };
    for user in ["site", "root"] {
        let session = open(&client(user, SLOW).await).await.unwrap();
        session.identify(&context(LIMIT)).await.unwrap();

        assert!(!is_running().await, "{user}");
        let context = context(LIMIT);
        let (result, ()) = tokio::join!(plugins(session.as_ref(), &context), async {
            while !is_running().await {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            context.cancel.cancel();
        });
        assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled, "{user}");
        // The server needs a moment to hear about it. On its own, the command
        // would go on for minutes.
        let stopped = tokio::time::timeout(Duration::from_secs(20), async {
            while is_running().await {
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
    let server = SshSettings::read(&settings).unwrap().to.server;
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

/// A site that a test may change, and shortcuts for doing so.
struct Changing(Box<dyn AdapterSession>);

impl Changing {
    async fn open(user: &str, folder: &str) -> Self {
        Self(open(&client(user, folder).await).await.unwrap())
    }

    async fn run<O: Operation>(&self, input: serde_json::Value) -> Result<serde_json::Value> {
        self.0.run(&O::ID, input, &context(LIMIT)).await
    }

    async fn on(&self, files: &[&str]) -> Result<serde_json::Value> {
        self.run::<PluginsActivate>(json!({ "files": files })).await
    }

    async fn off(&self, files: &[&str], all: bool) -> Result<serde_json::Value> {
        self.run::<PluginsDeactivate>(json!({ "files": files, "all": all }))
            .await
    }

    async fn active(&self) -> Vec<String> {
        let list = plugins(self.0.as_ref(), &context(LIMIT)).await.unwrap();
        let active = list.plugins.into_iter().filter(|plugin| plugin.active);
        active.map(|plugin| plugin.file).collect()
    }

    async fn problem(&self) -> Option<String> {
        let check = self.run::<SiteCheck>(json!({})).await.unwrap();
        check["problem"].as_str().map(str::to_owned)
    }

    async fn theme(&self) -> String {
        let list = self.run::<ThemesList>(json!({})).await.unwrap();
        let list: ThemesListOutput = serde_json::from_value(list).unwrap();
        let active = |theme: &&wpkeep_core::operations::Theme| theme.state == ThemeState::Active;
        list.themes.iter().find(active).unwrap().folder.clone()
    }
}

async fn option(name: &'static str) -> String {
    let command = Command::site_code("wp", "/home/site/switch")
        .unwrap()
        .option("--path=/home/site/switch")
        .option("option")
        .option("get")
        .option(name)
        .owned_by(crate::command::Owner::new("site"));
    as_root(command).await.trim().to_owned()
}

const PLAIN: &str = "plain/plain.php";
const ADDON: &str = "addon/addon.php";
const BASE: &str = "zbase/zbase.php";
const BREAKS: &str = "breaks/breaks.php";

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_switches_plugins_and_themes() {
    for user in ["site", "root"] {
        let site = Changing::open(user, "/home/site/switch").await;
        assert_eq!(site.active().await, Vec::<String>::new(), "{user}");
        assert_eq!(site.problem().await, None);

        // The plugin's own steps run, as they do in the dashboard.
        assert_eq!(site.on(&[PLAIN]).await.unwrap()["before"], json!([]));
        assert_eq!(option("plain").await, "on");
        let done = site.off(&[PLAIN], false).await.unwrap();
        assert_eq!(done["before"], json!([PLAIN]));
        assert_eq!(option("plain").await, "off");

        // Nothing happens unless the site is as the user saw it.
        site.on(&[PLAIN, BASE]).await.unwrap();
        for result in [
            site.on(&[PLAIN]).await,
            site.on(&["gone/gone.php"]).await,
            site.on(&["plain"]).await,
            site.off(&[ADDON], false).await,
            site.off(&[PLAIN], true).await,
        ] {
            let error = result.unwrap_err();
            assert_eq!(
                (error.code, error.effect),
                (ErrorCode::InvalidInput, Effect::None)
            );
        }
        assert_eq!(site.active().await, [PLAIN, BASE]);

        // Everything off, and exactly the same back on. One of them needs
        // another that comes later.
        site.on(&[ADDON]).await.unwrap();
        let before = site.off(&[ADDON, PLAIN, BASE], true).await.unwrap()["before"].clone();
        assert_eq!(before, json!([ADDON, PLAIN, BASE]));
        assert_eq!(site.active().await, Vec::<String>::new());
        site.on(&[ADDON, PLAIN, BASE]).await.unwrap();
        assert_eq!(site.active().await, [ADDON, PLAIN, BASE]);
        site.off(&[ADDON, PLAIN, BASE], true).await.unwrap();

        // Refused by WordPress, with and without a part that worked.
        let error = site.on(&["fatal/fatal.php"]).await.unwrap_err();
        assert_eq!(
            (error.code, error.effect),
            (ErrorCode::WordpressError, Effect::None)
        );
        assert!(
            error.message.contains("missing_at_once()"),
            "{}",
            error.message
        );
        let error = site.on(&[PLAIN, "fatal/fatal.php"]).await.unwrap_err();
        assert_eq!(
            (error.code, error.effect),
            (ErrorCode::PartialFailure, Effect::Partial)
        );
        assert_eq!(site.active().await, [PLAIN]);
        site.off(&[PLAIN], true).await.unwrap();

        // A plugin that breaks the site is noticed, and can be switched off.
        for (file, reason) in [
            (BREAKS, "missing_later()"),
            ("quits/quits.php", "didn't finish"),
        ] {
            site.on(&[file]).await.unwrap();
            let problem = site.problem().await.unwrap();
            assert!(problem.contains(reason), "{problem}");
            assert_eq!(site.active().await, [file]);
            site.off(&[file], false).await.unwrap();
            assert_eq!(site.problem().await, None);
        }

        let old = site.theme().await;
        let theme = |folder: &str, instead_of: &str| {
            site.run::<ThemesActivate>(json!({ "folder": folder, "instead_of": instead_of }))
        };
        let error = theme("broken-theme", "another").await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
        assert_eq!(site.theme().await, old);
        theme("broken-theme", &old).await.unwrap();
        assert!(site.problem().await.unwrap().contains("missing_in_theme()"));
        theme(&old, "broken-theme").await.unwrap();
        assert_eq!(site.theme().await, old);
        assert_eq!(site.problem().await, None);
    }

    let network = Changing::open("root", NETWORK).await;
    let error = network.on(&["hello.php"]).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Unsupported);
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_finishes_a_change_after_the_connection_is_lost() {
    for user in ["site", "root"] {
        let site = Changing::open(user, "/home/site/lost").await;
        let (result, ()) = tokio::join!(site.on(&["slow/slow.php"]), async {
            let running = || {
                Command::tool("pgrep")
                    .option("-f")
                    .option("home/site/lost.*activat[e]")
            };
            while as_root(running()).await.lines().count() < 2 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            // Long enough for the plugin's own slow step to have begun.
            tokio::time::sleep(Duration::from_secs(3)).await;
            site.0.close().await;
        });
        assert_eq!(result.unwrap_err().effect, Effect::Unknown, "{user}");

        // The plugin prints before and after the loss, to nobody.
        let again = Changing::open(user, "/home/site/lost").await;
        assert_eq!(again.active().await, Vec::<String>::new(), "still working");
        let finished = tokio::time::timeout(Duration::from_secs(30), async {
            while again.active().await.is_empty() {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });
        assert!(finished.await.is_ok(), "{user}");
        again.off(&["slow/slow.php"], true).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_updates_plugins_and_themes() {
    let test = async |user: &str| {
        let folder = format!("/home/site/updates-{user}");
        let mut site = Changing::open(user, &folder).await;
        let info = site
            .0
            .run(&SystemInfo::ID, json!({}), &context(LIMIT))
            .await;
        let info = info.unwrap();
        assert_eq!(info["wordpress_update"], "7.0.9");
        assert_eq!(info["wordpress_small_update"], "7.0.9");
        // WordPress switches that on for a new site, but not for a network.
        assert_eq!(info["wordpress_updates_itself"], "all");
        let update = |name: &str, from: &str, to: &str| {
            let file = format!("{name}/{name}.php");
            json!({ "name": file, "from": from, "to": to })
        };
        let version = async |site: &Changing, name: &str| {
            let list = plugins(site.0.as_ref(), &context(LIMIT)).await.unwrap();
            let found = list.plugins.into_iter().find(|plugin| plugin.name == name);
            let found = found.unwrap();
            assert!(found.active, "{name} must stay active");
            (found.version, found.update)
        };
        let old = ("1.0".to_owned(), Some("2.0".to_owned()));
        let new = ("2.0".to_owned(), None);
        assert_eq!(version(&site, "good").await, old);

        let copies = tempfile::tempdir().unwrap();
        let copy = copies.path().join(user);
        let code = RecoveryCode::random().text();
        let file = backup_file(&copy, &code).await;
        let account = client(user, &folder).await;
        back_up(&account, BackupScope::Content, file.clone())
            .await
            .unwrap();
        file.finish().await.unwrap();

        // Only the versions that the user saw.
        for input in [
            update("good", "0.9", "2.0"),
            update("good", "1.0", "1.5"),
            update("gone", "1.0", "2.0"),
        ] {
            let error = site.run::<PluginsUpdate>(input).await.unwrap_err();
            assert_eq!(
                (error.code, error.effect),
                (ErrorCode::InvalidInput, Effect::None)
            );
        }
        assert_eq!(version(&site, "good").await, old);

        site.run::<PluginsUpdate>(update("good", "1.0", "2.0"))
            .await
            .unwrap();
        assert_eq!(version(&site, "good").await, new);
        let theme = json!({ "name": "look", "from": "1.0", "to": "2.0" });
        site.run::<ThemesUpdate>(theme.clone()).await.unwrap();
        let error = site.run::<ThemesUpdate>(theme).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);

        let failed = site
            .run::<PluginsUpdate>(update("missing", "1.0", "2.0"))
            .await;
        let error = failed.unwrap_err();
        assert_eq!(
            (error.code, error.effect),
            (ErrorCode::WordpressError, Effect::None)
        );
        assert!(
            error.message.contains("The download failed."),
            "{}",
            error.message
        );
        assert_eq!(version(&site, "missing").await, old);
        assert_eq!(site.problem().await, None);

        let (result, ()) = tokio::join!(
            site.run::<PluginsUpdate>(update("slow", "1.0", "2.0")),
            async {
                let pattern = if user == "root" {
                    "updates-root.*update slo[w]"
                } else {
                    "updates-site.*update slo[w]"
                };
                let running = || Command::tool("pgrep").option("-f").option(pattern);
                while as_root(running()).await.is_empty() {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                site.0.close().await;
            }
        );
        assert_eq!(result.unwrap_err().effect, Effect::Unknown, "{user}");
        site = Changing::open(user, &folder).await;
        let finished = tokio::time::timeout(Duration::from_secs(30), async {
            // WordPress takes the old folder away before it puts the new one
            // there, so the plugin can be missing for a moment.
            let is_new = async || {
                let list = plugins(site.0.as_ref(), &context(LIMIT)).await.unwrap();
                list.plugins
                    .iter()
                    .any(|plugin| plugin.name == "slow" && plugin.version == new.0)
            };
            while !is_new().await {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });
        assert!(finished.await.is_ok(), "{user}");
        assert_eq!(version(&site, "slow").await, new);

        // The update itself works, and the site doesn't start any more.
        site.run::<PluginsUpdate>(update("breaks", "1.0", "2.0"))
            .await
            .unwrap();
        assert_eq!(version(&site, "breaks").await, new);
        let problem = site.problem().await.unwrap();
        assert!(problem.contains("missing_in_new_version()"), "{problem}");

        // The old versions come back from the backup.
        let put_back = async |operation: OperationId, name: &str, version: &str| {
            let folder = if operation == PluginsPutBack::ID {
                "plugins"
            } else {
                "themes"
            };
            let item = name.split('/').next().unwrap();
            let code = RecoveryCode::parse(&code).unwrap();
            let mut context = context(LIMIT);
            context.restore = Some(Arc::new(BackupContent::open_one(&copy, code, folder, item)));
            let input = json!({ "name": name, "version": version });
            site.0.run(&operation, input, &context).await
        };
        put_back(PluginsPutBack::ID, "breaks/breaks.php", "1.0")
            .await
            .unwrap();
        // WordPress offers the update again once it next asks for updates.
        assert_eq!(version(&site, "breaks").await.0, old.0);
        assert_eq!(site.problem().await, None);
        put_back(ThemesPutBack::ID, "look", "1.0").await.unwrap();
        let error = put_back(PluginsPutBack::ID, "gone/gone.php", "1.0")
            .await
            .unwrap_err();
        assert_eq!(error.effect, Effect::None);
        assert!(error.message.contains("doesn't have it"), "{error:?}");
        let left = Command::tool("find")
            .value("", &format!("{folder}/wp-content"))
            .unwrap()
            .option("-name")
            .option(".wpkeep-*");
        assert_eq!(as_root(left).await, "");

        // WordPress itself.
        let version = async |site: &Changing| {
            let context = context(LIMIT);
            let info = site.0.run(&SystemInfo::ID, json!({}), &context).await;
            info.unwrap()["wordpress_version"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let wordpress =
            |from: &str, to: &str| site.run::<WordpressUpdate>(json!({ "from": from, "to": to }));
        for (from, to) in [("6.9", "7.0.9"), ("7.0", "7.0.5")] {
            let error = wordpress(from, to).await.unwrap_err();
            assert_eq!(
                (error.code, error.effect),
                (ErrorCode::InvalidInput, Effect::None)
            );
        }
        let error = wordpress("7.0", "7.9").await.unwrap_err();
        assert_eq!(error.effect, Effect::None, "{}", error.message);
        assert!(error.message.contains("newer PHP"), "{}", error.message);
        assert_eq!(version(&site).await, "7.0");

        // The database comes along too, or this would fail.
        wordpress("7.0", "7.0.9").await.unwrap();
        assert_eq!(version(&site).await, "7.0.9");
        assert_eq!(site.problem().await, None);
    };
    tokio::join!(test("site"), test("root"));
}

async fn back_up(client: &Client, scope: BackupScope, file: Arc<BackupFile>) -> Result<()> {
    back_up_with(client, SiteBackupInput::usual(scope), file).await
}

async fn back_up_with(
    client: &Client,
    input: SiteBackupInput,
    file: Arc<BackupFile>,
) -> Result<()> {
    let session = open(client).await.unwrap();
    let mut context = context(COPY_LIMIT);
    context.backup = Some(file);
    let input = serde_json::to_value(input).unwrap();
    session.run(&SiteBackup::ID, input, &context).await?;
    Ok(())
}

async fn backup_file(path: &std::path::Path, code: &str) -> Arc<BackupFile> {
    let about = BackupAbout {
        site: "Copied".to_owned(),
        address: "https://copied.test".to_owned(),
        started_at: time::OffsetDateTime::now_utc(),
        wordpress_version: None,
        copied: SiteBackupInput::usual(BackupScope::Content),
    };
    let code = RecoveryCode::parse(code).unwrap();
    Arc::new(
        BackupFile::create(path.to_owned(), code, about)
            .await
            .unwrap(),
    )
}

fn docker(arguments: &[&str]) {
    let output = std::process::Command::new("docker")
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The whole way: from the server into an encrypted file, from there into a
/// normal ZIP file, and by hand into an empty site.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the test server"]
async fn real_server_copies_a_site_that_can_be_restored() {
    let container = std::env::var("WPKEEP_TEST_CONTAINER").unwrap();
    let folder = tempfile::tempdir().unwrap();
    for (name, user, scope) in [
        ("site", "site", BackupScope::Content),
        ("root", "root", BackupScope::Content),
        ("everything", "site", BackupScope::Everything),
    ] {
        let path = folder.path().join(name);
        let zip = folder.path().join(format!("{name}.zip"));
        let code = RecoveryCode::random().text();
        let again = || RecoveryCode::parse(&code).unwrap();

        let file = backup_file(&path, &code).await;
        let client = client(user, "/home/site/copied").await;
        back_up(&client, scope, file.clone()).await.unwrap();
        file.finish().await.unwrap();
        let found = check_backup(&path, again(), Default::default())
            .await
            .unwrap();
        assert!(found.files > 5 && found.bytes > 9_000_000);
        assert_eq!(found.links, 1);
        save_backup_as_zip(&path, again(), &zip, Default::default())
            .await
            .unwrap();
        docker(&[
            "cp",
            zip.to_str().unwrap(),
            &format!("{container}:/opt/{name}.zip"),
        ]);
        docker(&["exec", &container, "bash", "/opt/restore.sh", name]);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the test server"]
async fn real_server_never_calls_half_a_copy_a_backup() {
    let folder = tempfile::tempdir().unwrap();
    let code = RecoveryCode::random().text();
    let attempt = async |user: &str, site: &str| {
        let path = folder
            .path()
            .join(format!("{user}{}", site.replace('/', "-")));
        let file = backup_file(&path, &code).await;
        let client = client(user, site).await;
        let result = back_up(&client, BackupScope::Content, file.clone()).await;
        file.discard().await;
        assert!(!path.exists());
        result
    };
    // One file is missing in the copy.
    let error = attempt("site", "/home/site/hidden").await.unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    assert_eq!(error.effect, Effect::None);
    // Root copies as the site's owner, so it sees no more than that.
    let error = attempt("root", "/home/site/hidden").await.unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    assert!(attempt("site", "/home/site/broken").await.is_err());

    // A file that takes nothing more ends the copy.
    let path = folder.path().join("taken");
    let file = backup_file(&path, &code).await;
    file.expect(None).await.unwrap();
    let client = client("site", "/home/site/copied").await;
    assert!(
        back_up(&client, BackupScope::Database, file.clone())
            .await
            .is_err()
    );
    file.discard().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the test server"]
async fn real_server_leaves_out_the_tables_that_the_user_names() {
    let folder = tempfile::tempdir().unwrap();
    let code = RecoveryCode::random().text();
    let client = client("site", "/home/site/copied").await;
    let mut sizes = Vec::new();
    for (name, tables, works) in [
        ("whole", vec![], true),
        ("less", vec!["plugin_d*", "not_there"], true),
        ("nothing", vec!["wp_*", "plugin_data"], false),
    ] {
        let path = folder.path().join(name);
        let file = backup_file(&path, &code).await;
        let input = SiteBackupInput {
            leave_out_tables: tables.into_iter().map(str::to_owned).collect(),
            ..SiteBackupInput::usual(BackupScope::Database)
        };
        let result = back_up_with(&client, input, file.clone()).await;
        assert_eq!(result.is_ok(), works, "{name}");
        if works {
            file.finish().await.unwrap();
            let code = RecoveryCode::parse(&code).unwrap();
            let found = check_backup(&path, code, Default::default()).await;
            sizes.push(found.unwrap().bytes);
        } else {
            file.discard().await;
        }
    }
    // The table holds 3000 rows of 2000 letters.
    assert!(sizes[0] > sizes[1] + 6_000_000, "{sizes:?}");
}

/// Parts that no real backup has.
struct Parts(std::sync::Mutex<Vec<(BackupPart, Vec<u8>)>>);

#[async_trait::async_trait]
impl BackupSource for Parts {
    async fn next(&self) -> Result<Option<BackupPart>> {
        let mut parts = self.0.lock().unwrap();
        parts.retain(|(_, data)| data != b"read");
        Ok(parts.first().map(|(part, _)| part.clone()))
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        let mut parts = self.0.lock().unwrap();
        let data = std::mem::replace(&mut parts[0].1, b"read".to_vec());
        Ok((data != b"read").then_some(data))
    }
}

/// Damages `site` after a backup of it. Answers what a restore needs.
async fn damaged(
    folder: &std::path::Path,
    client: &Client,
    site: &str,
    scope: BackupScope,
) -> (Arc<BackupContent>, serde_json::Value) {
    let path = folder.join(site);
    let code = RecoveryCode::random().text();
    let file = backup_file(&path, &code).await;
    back_up(client, scope, file.clone()).await.unwrap();
    file.finish().await.unwrap();
    compare("remember", site);
    compare("damage", site);
    let code = || RecoveryCode::parse(&code).unwrap();
    let found = check_backup(&path, code(), Default::default()).await;
    let input = SiteRestoreInput {
        backup: BackupId::random(),
        copied: SiteBackupInput::usual(scope),
        bytes: found.unwrap().bytes,
    };
    let content = Arc::new(BackupContent::open(&path, code()));
    (content, serde_json::to_value(input).unwrap())
}

fn compare(does: &str, site: &str) {
    let container = std::env::var("WPKEEP_TEST_CONTAINER").unwrap();
    docker(&["exec", &container, "bash", "/opt/compare.sh", does, site]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the test server"]
async fn real_server_puts_a_damaged_site_back() {
    let folder = tempfile::tempdir().unwrap();
    let test = async |name: &str, user: &str, scope| {
        let client = client(user, &format!("/home/site/{name}")).await;
        let (content, input) = damaged(folder.path(), &client, name, scope).await;
        let session = open(&client).await.unwrap();
        let mut context = context(COPY_LIMIT);
        context.restore = Some(content);
        session
            .run(&SiteRestore::ID, input, &context)
            .await
            .unwrap();
        compare("same", name);
        let check = session.run(&SiteCheck::ID, json!({}), &context).await;
        assert_eq!(check.unwrap(), json!({ "problem": null }), "{name}");
    };
    tokio::join!(
        test("back_site", "site", BackupScope::Content),
        test("back_root", "root", BackupScope::Content),
        test("back_everything", "site", BackupScope::Everything),
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the test server"]
async fn real_server_undoes_a_restore_that_fails() {
    let site = "back_fails";
    let client = client("site", &format!("/home/site/{site}")).await;
    let session = open(&client).await.unwrap();
    // WordPress adds something to its database when it starts the first time.
    session
        .run(&SiteCheck::ID, json!({}), &context(LIMIT))
        .await
        .unwrap();
    compare("remember", site);
    let sql =
        "-- MySQL dump\nDROP TABLE IF EXISTS wp_options;\nCREATE TABLE wp_options (id INT);\n";
    let sent = |sql: &str| {
        let files = |folder: &str| BackupPart::Files {
            folder: folder.to_owned(),
        };
        let nothing = || vec![0; 10_240];
        Arc::new(Parts(std::sync::Mutex::new(vec![
            (BackupPart::Database, sql.as_bytes().to_vec()),
            (files("wp-content"), nothing()),
            (files("wp-content/uploads"), nothing()),
        ])))
    };
    let input = SiteRestoreInput {
        backup: BackupId::random(),
        copied: SiteBackupInput::usual(BackupScope::Content),
        bytes: 1000,
    };
    let restore = async |parts: Arc<Parts>, context: &mut RunContext| {
        context.restore = Some(parts);
        let input = serde_json::to_value(&input).unwrap();
        session.run(&SiteRestore::ID, input, context).await
    };

    // The database breaks off after its first table.
    let broken = format!("{sql}CREATE TABLE;\n");
    let error = restore(sent(&broken), &mut context(COPY_LIMIT))
        .await
        .unwrap_err();
    assert!(
        error.message.contains("database from the backup"),
        "{error:?}"
    );
    assert_eq!(error.effect, Effect::None);
    compare("same", site);

    // One of the folders can't be moved.
    let error = restore(sent(sql), &mut context(COPY_LIMIT))
        .await
        .unwrap_err();
    assert!(error.message.contains("as it was before"), "{error:?}");
    assert_eq!(error.effect, Effect::None);
    compare("same", site);

    // Cancelled at the last moment.
    let mut context = context(COPY_LIMIT);
    let cancel = context.cancel.clone();
    context.on_progress = Some(Arc::new(move |now| {
        if now.phase == RESTORE_BEGINS {
            cancel.cancel();
        }
    }));
    let error = restore(sent(sql), &mut context).await.unwrap_err();
    assert_eq!(
        (error.code, error.effect),
        (ErrorCode::Cancelled, Effect::None)
    );
    compare("same", site);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the test server"]
async fn real_server_finishes_a_restore_without_a_connection() {
    let site = "back_cut";
    let folder = tempfile::tempdir().unwrap();
    let client = client("site", &format!("/home/site/{site}")).await;
    let (content, input) = damaged(folder.path(), &client, site, BackupScope::Content).await;
    let session = open(&client).await.unwrap();
    let begins = Arc::new(tokio::sync::Notify::new());
    let mut context = context(COPY_LIMIT);
    context.restore = Some(content);
    let tell = begins.clone();
    context.on_progress = Some(Arc::new(move |now| {
        if now.phase == RESTORE_BEGINS {
            tell.notify_one();
        }
    }));
    let page = || {
        Command::tool("find")
            .value("", &format!("/home/site/{site}/.maintenance"))
            .unwrap()
    };
    let restore = SiteRestore::ID;
    let (result, ()) = tokio::join!(session.run(&restore, input, &context), async {
        begins.notified().await;
        while as_root(page()).await.is_empty() {}
        session.close().await;
    });
    assert_eq!(result.unwrap_err().effect, Effect::Unknown);
    let finished = tokio::time::timeout(Duration::from_secs(40), async {
        while !as_root(page()).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        // It tidies up last.
        tokio::time::sleep(Duration::from_secs(4)).await;
    });
    assert!(finished.await.is_ok());
    compare("same", site);
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_lists_overdue_tasks() {
    for (folder, disabled, address) in [
        (TRICKY, false, "https://tricky.test"),
        ("/home/site/late", true, "https://late.test/wp"),
    ] {
        let session = open(&client("site", folder).await).await.unwrap();
        let status = session
            .run(&CronStatus::ID, json!({}), &context(LIMIT))
            .await
            .unwrap();
        let status: CronStatusOutput = serde_json::from_value(status).unwrap();
        assert_eq!(status.disabled, Some(disabled));
        assert_eq!(status.address.as_deref(), Some(address));
        // WordPress plans some tasks of its own.
        assert!(status.scheduled > status.overdue);
        let late = status
            .overdue_tasks
            .iter()
            .filter(|task| task.hook == "wpkeep_late");
        assert_eq!(late.count(), usize::from(disabled));
    }
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_runs_overdue_tasks() {
    let session = open(&client("site", "/home/site/cron").await)
        .await
        .unwrap();
    let run = async || {
        session
            .run(&CronRun::ID, json!({}), &context(LIMIT))
            .await
            .map(|answer| serde_json::from_value::<CronRunOutput>(answer).unwrap())
    };
    let late = async || {
        let status = session
            .run(&CronStatus::ID, json!({}), &context(LIMIT))
            .await
            .unwrap();
        let status: CronStatusOutput = serde_json::from_value(status).unwrap();
        let tasks = status.overdue_tasks.iter().map(|task| task.hook.clone());
        tasks
            .filter(|hook| hook.starts_with("wpkeep_"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        late().await,
        ["wpkeep_first", "wpkeep_crash", "wpkeep_last"]
    );
    // Reading didn't start the tasks or set WordPress's lock.
    let first = run().await.unwrap_err();
    if first.code == ErrorCode::Unsupported {
        // The server with the older WP-CLI. Nothing ran.
        assert_eq!(late().await.len(), 3);
        return;
    }
    assert_eq!(first.effect, Effect::Partial, "{first:?}");
    assert!(first.message.contains("missing_in_task()"), "{first:?}");
    assert_eq!(late().await, ["wpkeep_last"]);
    // The crashed run left WordPress's lock behind.
    assert_eq!(run().await, Ok(CronRunOutput::Locked));
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert_eq!(run().await, Ok(CronRunOutput::Ran));
    assert_eq!(late().await, Vec::<String>::new());
}

/// Everything that the database of this site holds.
async fn stored(database: &'static str) -> String {
    let dump = Command::tool("mysqldump")
        .option("--skip-dump-date")
        .option("--skip-extended-insert")
        .option(database);
    let text = as_root(dump).await;
    assert!(text.contains("users_can_register"));
    text
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_reads_health_and_changes_nothing() {
    const UNWELL: &str = "/home/site/unwell";
    let before = stored("unwell").await;
    for user in ["site", "root"] {
        let session = open(&client(user, UNWELL).await).await.unwrap();
        let read = async |operation: OperationId| {
            let answer = session.run(&operation, json!({}), &context(LIMIT)).await;
            answer.unwrap()
        };
        let settings = read(SiteHealth::ID).await;
        assert!(!settings.to_string().contains(password().as_str()));
        let settings: SiteHealthOutput = serde_json::from_value(settings).unwrap();
        assert_eq!(settings.error_log, Some(ErrorLog::Usual));
        let info: SystemInfoOutput = serde_json::from_value(read(SystemInfo::ID).await).unwrap();
        let tasks: CronStatusOutput = serde_json::from_value(read(CronStatus::ID).await).unwrap();
        let now = time::OffsetDateTime::now_utc();
        let known = Known {
            environment: Environment::Production,
            info: Some(&info),
            settings: Some(&settings),
            tasks: Some((&tasks, now)),
            outside: None,
        };
        let report = examine(known, now);
        // The site has no HTTPS, so only its log is left for the outside.
        assert_eq!(report.unknown, [Check::PublicLog]);
        let found: Vec<_> = report.findings.iter().map(Finding::check).collect();
        let mut expected = vec![Check::ErrorsShown, Check::OpenRegistration, Check::Https];
        // One of the two test servers has PHP 7.4.
        if info.php_version.starts_with("7.") {
            expected.push(Check::PhpSupport);
        }
        expected.extend([Check::LateTasks, Check::HiddenFromSearch]);
        assert_eq!(found, expected);
    }
    assert!(before == stored("unwell").await, "reading changed the site");
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn real_server_reads_the_health_of_ordinary_and_noisy_sites() {
    for (user, folder) in [("site", TRICKY), ("other", NETWORK)] {
        let session = open(&client(user, folder).await).await.unwrap();
        let settings = session
            .run(&SiteHealth::ID, json!({}), &context(LIMIT))
            .await
            .unwrap();
        let settings: SiteHealthOutput = serde_json::from_value(settings).unwrap();
        assert_eq!(settings.errors_shown, Some(false), "{folder}");
        assert_eq!(settings.error_log, Some(ErrorLog::Off));
        assert_eq!(settings.registration, Some(Registration::Closed));
        assert_eq!(settings.hidden_from_search, Some(false));
        assert!(settings.home.unwrap().starts_with("https://"));
        assert!(settings.address.unwrap().starts_with("https://"));
    }
}
