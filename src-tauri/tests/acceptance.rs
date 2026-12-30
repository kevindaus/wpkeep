//! The acceptance tests of Phase 2, on the app's real backend and database.
//! Only the vault and the two connections are fakes.
#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};

use serde_json::json;
use wpkeep::backend::Backend;
use wpkeep_core::{
    connections::SiteDetails,
    contracts::{
        Adapter, AdapterKind, ConnectionStatus, CredentialKind, Environment, ErrorCode, Operation,
        ProfileId, SecretBytes, SiteId, VaultStatus,
    },
    operations::{PluginsDeactivate, PluginsList, SiteCheck, SystemInfo, ThemesList},
};
use wpkeep_testkit::{FakeAdapter, FakeVault, SECRET_MARKER};

struct Computer {
    folder: tempfile::TempDir,
    vault: Arc<FakeVault>,
    ssh: FakeAdapter,
    agent: FakeAdapter,
}

impl Computer {
    fn new() -> Self {
        let adapter = |kind: AdapterKind, password: &str| {
            let info = json!({
                "wordpress_version": "7.0",
                "php_version": kind.as_str(),
                "php_source": "website",
                "multisite": false
            });
            let plugins = json!({ "plugins": [{
                "file": "a/a.php", "name": "A", "version": "1", "active": true, "update": null
            }] });
            let themes = json!({ "themes": [{
                "folder": "b", "name": "B", "version": "2", "state": "active", "update": null
            }] });
            let answers = [
                (SystemInfo::ID, info),
                (PluginsList::ID, plugins),
                (ThemesList::ID, themes),
                (SiteCheck::ID, json!({ "problem": "It broke." })),
                (PluginsDeactivate::ID, json!({ "before": ["a/a.php"] })),
            ];
            FakeAdapter::new(kind, answers).with_password(&format!("{SECRET_MARKER}-{password}"))
        };
        Self {
            folder: tempfile::tempdir().unwrap(),
            vault: Arc::default(),
            ssh: adapter(AdapterKind::SSH, "one"),
            agent: adapter(AdapterKind::AGENT, "two"),
        }
    }

    async fn start(&self) -> Backend {
        let adapters: Vec<Arc<dyn Adapter>> =
            vec![Arc::new(self.ssh.clone()), Arc::new(self.agent.clone())];
        Backend::open_with_vault(self.folder.path(), self.vault.clone(), |_| adapters)
            .await
            .unwrap()
    }
}

async fn add(app: &Backend, name: &str, adapter: &FakeAdapter) -> (SiteId, ProfileId) {
    let details = SiteDetails {
        name: name.to_owned(),
        url: format!("https://{name}.example.com"),
        environment: Environment::Production,
        linked_site: None,
        category: None,
        tags: Vec::new(),
    };
    let site = app.connections.add_site(details).await.unwrap().id;
    let profile = app
        .connections
        .add_profile(site, adapter.kind(), BTreeMap::new())
        .await
        .unwrap()
        .id;
    app.connections
        .set_credential(
            profile,
            CredentialKind::Password,
            SecretBytes::new(adapter.password().into_bytes()),
        )
        .await
        .unwrap();
    (site, profile)
}

async fn php_version(app: &Backend, site: SiteId) -> Result<String, ErrorCode> {
    app.run("test".to_owned(), site, SystemInfo::ID, json!({}), None)
        .await
        .unwrap()
        .result
        .map(|info| info["php_version"].as_str().unwrap().to_owned())
        .map_err(|error| error.code)
}

fn contains_secret(folder: &Path) -> bool {
    contains(folder, SECRET_MARKER.as_bytes())
}

fn contains(folder: &Path, wanted: &[u8]) -> bool {
    std::fs::read_dir(folder).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            return contains(&path, wanted);
        }
        std::fs::read(path)
            .is_ok_and(|bytes| bytes.windows(wanted.len()).any(|window| window == wanted))
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn two_sites_survive_a_restart_and_removing_one_leaves_the_other() {
    let computer = Computer::new();
    let (a, b) = {
        let app = computer.start().await;
        let (a, _) = add(&app, "a", &computer.ssh).await;
        let (b, _) = add(&app, "b", &computer.agent).await;
        (a, b)
    };

    let app = computer.start().await;
    assert_eq!(app.connections.sites().len(), 2);
    assert_eq!(php_version(&app, a).await.as_deref(), Ok("ssh"));
    assert_eq!(php_version(&app, b).await.as_deref(), Ok("agent"));

    app.connections.remove_site(a).await.unwrap();
    assert!(!computer.vault.contains(a));
    assert!(computer.vault.contains(b));
    assert_eq!(php_version(&app, b).await.as_deref(), Ok("agent"));
    assert!(!contains_secret(computer.folder.path()));

    drop(app);
    let app = computer.start().await;
    assert_eq!(app.connections.sites().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_and_themes_are_remembered_after_a_restart() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    add(&app, "unread", &computer.agent).await;
    let read = async |operation| {
        let outcome = app
            .run("test".to_owned(), site, operation, json!({}), None)
            .await;
        assert!(outcome.unwrap().result.is_ok());
    };
    assert!(app.software().await.unwrap().is_empty());
    read(SystemInfo::ID).await;
    read(PluginsList::ID).await;
    assert!(app.software().await.unwrap()[0].themes.is_none());
    read(ThemesList::ID).await;
    read(SiteCheck::ID).await;
    drop(app);

    let app = computer.start().await;
    let software = app.software().await.unwrap();
    assert_eq!(software.len(), 1);
    assert_eq!(software[0].site, site);
    assert_eq!(software[0].info.as_ref().unwrap().php_version, "ssh");
    assert_eq!(software[0].plugins.as_ref().unwrap()[0].name, "A");
    assert_eq!(software[0].themes.as_ref().unwrap()[0].folder, "b");
    assert_eq!(software[0].problem.as_deref(), Some("It broke."));
    app.connections.remove_site(site).await.unwrap();
    assert!(app.software().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_site_changes_only_as_the_user_confirmed() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    let input = |file| json!({ "files": [file], "all": false });
    let change = async |file, confirmation| {
        let id = PluginsDeactivate::ID;
        let outcome = app.run("test".to_owned(), site, id, input(file), confirmation);
        outcome.await.unwrap().result.map_err(|error| error.code)
    };
    let changes = || {
        let runs = computer.ssh.runs();
        runs.iter()
            .filter(|(id, _)| *id == PluginsDeactivate::ID)
            .count()
    };
    let refused = Err(ErrorCode::ConfirmationRequired);

    assert_eq!(change("a/a.php", None).await, refused);
    let confirm = || app.confirm(site, &PluginsDeactivate::ID, input("a/a.php"));
    let other = Some(confirm().unwrap());
    assert_eq!(change("b/b.php", other).await, refused);
    assert_eq!(changes(), 0);

    let token = Some(confirm().unwrap());
    assert!(change("a/a.php", token.clone()).await.is_ok());
    assert_eq!(change("a/a.php", token).await, refused);
    assert_eq!(changes(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_blocks_saving_and_connecting_until_it_is_unlocked() {
    let computer = Computer::new();
    let (site, profile) = {
        let app = computer.start().await;
        add(&app, "a", &computer.ssh).await
    };

    computer.vault.set_status(VaultStatus::Locked);
    let app = computer.start().await;
    let error = app
        .connections
        .set_credential(
            profile,
            CredentialKind::Password,
            SecretBytes::new(format!("{SECRET_MARKER}-new").into_bytes()),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::VaultLocked);
    assert_eq!(php_version(&app, site).await, Err(ErrorCode::VaultLocked));
    assert!(!contains_secret(computer.folder.path()));

    computer.vault.set_status(VaultStatus::Ready);
    app.unlock_vault(SecretBytes::new(Vec::new()))
        .await
        .unwrap();
    for _ in 0..100 {
        if app.connections.site(site).unwrap().status == ConnectionStatus::Ready {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the site did not reconnect");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_operation_can_be_cancelled_by_its_request() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    assert!(php_version(&app, site).await.is_ok());
    computer.ssh.set_delay(Duration::from_secs(20));
    let (result, ()) = tokio::join!(php_version(&app, site), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        app.cancel("another request");
        app.cancel("test");
    });
    assert_eq!(result, Err(ErrorCode::Cancelled));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_waits_for_running_work_and_holds_back_new_work() {
    let computer = Computer::new();
    let app = Arc::new(computer.start().await);
    let (site, _) = add(&app, "a", &computer.ssh).await;
    assert!(php_version(&app, site).await.is_ok());
    computer.ssh.set_delay(Duration::from_millis(500));

    let running = tokio::spawn({
        let app = app.clone();
        async move { php_version(&app, site).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let waiting = app.wait_until_idle();
    tokio::pin!(waiting);
    let early = tokio::time::timeout(Duration::from_millis(50), &mut waiting).await;
    assert!(early.is_err(), "the operation was still running");

    let run = || app.run("new".to_owned(), site, SystemInfo::ID, json!({}), None);
    assert_eq!(run().await.unwrap_err().code, ErrorCode::UpdateFailed);
    let idle = waiting.await;
    assert!(running.await.unwrap().is_ok());
    assert_eq!(run().await.unwrap_err().code, ErrorCode::UpdateFailed);

    // The update failed, so work goes on.
    drop(idle);
    assert!(run().await.unwrap().result.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_updated_app_can_start_before_the_old_one_has_closed() {
    let computer = Computer::new();
    let old = computer.start().await;
    old.make_way();
    let _new = computer.start().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_copy_of_the_app_is_refused() {
    let computer = Computer::new();
    let _first = computer.start().await;
    let second = Backend::open_with_vault(computer.folder.path(), computer.vault.clone(), |_| {
        Vec::new()
    })
    .await;
    let error = second.err().unwrap();
    assert!(error.message.contains("already open"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_file_is_saved_encrypted_and_only_for_ssh() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, agent) = add(&app, "a", &computer.agent).await;
    let settings = [("host", "ssh.example.com"), ("user", "a"), ("path", "/srv")]
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
    let ssh = app
        .connections
        .add_profile(site, AdapterKind::SSH, settings.into())
        .await
        .unwrap()
        .id;
    let keys = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/wpkeep-ssh/tests/keys");

    let error = app.import_key(ssh, &keys.join("ed25519.pub"), None).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::InvalidInput);
    let error = app.import_key(ssh, &keys.join("nothing"), None).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::InvalidInput);
    let error = app.import_key(agent, &keys.join("ed25519"), None).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::InvalidInput);
    assert!(app.connections.profile(ssh).unwrap().credential.is_none());

    app.import_key(ssh, &keys.join("ed25519"), None)
        .await
        .unwrap();
    assert!(app.connections.profile(ssh).unwrap().credential.is_some());
    assert!(!contains(computer.folder.path(), b"OPENSSH PRIVATE KEY"));
    assert_eq!(app.offered_host_key(ssh).await.unwrap(), None);
    assert!(app.offered_host_key(agent).await.is_err());
}
