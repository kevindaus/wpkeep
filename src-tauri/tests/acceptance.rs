//! The acceptance tests of Phase 2, on the app's real backend and database.
//! Only the vault and the two connections are fakes.
#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};

use jiff::{ToSpan, ZonedDateTime};
use serde_json::json;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use wpkeep::{
    backend::Backend,
    views::{
        BackupView, RestoreStage, RestoreView, UpdateItem, UpdateRunStage, UpdateState, UpdatedBy,
    },
};
use wpkeep_core::{
    connections::SiteDetails,
    contracts::{
        Adapter, AdapterKind, BackupPart, ConnectionStatus, CredentialKind, Environment, ErrorCode,
        FileChange, OldFiles, Operation, ProfileId, SecretBytes, SiteId, VaultStatus, WpKeepError,
    },
    health::{Check, Finding},
    operations::{
        BackupSchedule, BackupScope, BackupSettings, CronStatus, LeftOut, PluginsDeactivate,
        PluginsList, PluginsPutBack, PluginsUpdate, SiteBackup, SiteCheck, SiteHealth, SiteRestore,
        SystemInfo, ThemesList, UpdateKind, UpdateSettings,
    },
};
use wpkeep_infra::{BackupState, StartedBy};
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
            let mut answers = vec![
                (SystemInfo::ID, info),
                (PluginsList::ID, plugins),
                (ThemesList::ID, themes),
                (SiteCheck::ID, json!({ "problem": "It broke." })),
                (PluginsDeactivate::ID, json!({ "before": ["a/a.php"] })),
                (PluginsUpdate::ID, json!({})),
                (PluginsPutBack::ID, json!({})),
                (SiteBackup::ID, json!({ "changed_files": 2 })),
                (SiteRestore::ID, json!({})),
            ];
            // As in the agent that is out now.
            if kind == AdapterKind::SSH {
                answers.extend([(SiteHealth::ID, json!({})), (CronStatus::ID, json!({}))]);
            }
            let files = BackupPart::Files {
                folder: "wp-content".to_owned(),
            };
            FakeAdapter::new(kind, answers)
                .with_password(&format!("{SECRET_MARKER}-{password}"))
                .with_backup([
                    (
                        BackupPart::Database,
                        format!("{SECRET_MARKER}-row").into_bytes(),
                    ),
                    (files, files_with_a_plugin()),
                ])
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
        url: format!("https://{name}.invalid"),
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

    let mut old_files = Vec::new();
    for site in [a, b] {
        let about = OldFiles {
            path: "index.php".to_owned(),
            change: FileChange::Replaced,
        };
        let copy = app.old_files.of(site).begin(about, 1).await.unwrap();
        let id = copy.keep().await.unwrap();
        old_files.push(
            computer
                .folder
                .path()
                .join("old-files")
                .join(id.to_string()),
        );
    }

    app.remove_site(a).await.unwrap();
    assert!(!old_files[0].exists());
    assert!(old_files[1].exists());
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
async fn health_is_remembered_and_follows_later_reads() {
    let computer = Computer::new();
    let late = |due_at: &str| {
        json!({
            "disabled": false, "address": null, "scheduled": 1, "overdue": 1, "next_at": null,
            "overdue_tasks": [{ "hook": "mail", "due_at": due_at }]
        })
    };
    computer
        .ssh
        .set_answer(CronStatus::ID, late("2026-01-01T00:00:00Z"));
    computer.ssh.set_answer(
        SiteHealth::ID,
        json!({
            "errors_shown": true,
            "error_log": "off",
            "registration": { "state": "closed" },
            "home": "http://a.invalid",
            "address": "http://a.invalid",
            "hidden_from_search": false
        }),
    );
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    let (other, _) = add(&app, "b", &computer.agent).await;
    assert!(app.health.list().await.unwrap().is_empty());
    let mut changes = app.health.changes();
    app.check_health("one".to_owned(), site).await.unwrap();
    changes.try_recv().unwrap();
    // Health is no software.
    assert!(app.software().await.unwrap().is_empty());
    let ignore = app.health.ignore(site, Check::ErrorsShown, true);
    ignore.await.unwrap();
    drop(app);

    let app = computer.start().await;
    let found = async || {
        let list = app.health.list().await.unwrap();
        let view = list.into_iter().find(|view| view.site == site).unwrap();
        assert_eq!((view.has_settings, &view.problem), (true, &None));
        let open = view.findings.iter().filter(|finding| !finding.ignored);
        open.map(|open| open.finding.check()).collect::<Vec<_>>()
    };
    assert_eq!(found().await, [Check::Https, Check::LateTasks]);

    // The tasks ran, and were read again.
    let now = OffsetDateTime::now_utc().format(&Rfc3339).unwrap();
    computer.ssh.set_answer(CronStatus::ID, late(&now));
    let run = app.run("two".to_owned(), site, CronStatus::ID, json!({}), None);
    assert!(run.await.unwrap().result.is_ok());
    assert_eq!(found().await, [Check::Https]);

    // This connection can't read the settings, which is no failure.
    app.check_health("three".to_owned(), other).await.unwrap();
    let list = app.health.list().await.unwrap();
    let view = list.iter().find(|view| view.site == other).unwrap();
    assert!(!view.has_settings);
    assert_eq!(view.problem, None);
    assert!(view.unknown.contains(&Check::ErrorsShown));

    // A failure says why, and nothing old stays as if it were true.
    computer
        .ssh
        .fail_next_run(WpKeepError::harmless(ErrorCode::WpCliFailed, "It broke."));
    app.check_health("four".to_owned(), site).await.unwrap();
    let list = app.health.list().await.unwrap();
    let view = list.iter().find(|view| view.site == site).unwrap();
    assert_eq!(view.problem.as_deref(), Some("It broke."));
    assert!(
        !view
            .findings
            .iter()
            .any(|open| open.finding == Finding::ErrorsShown)
    );

    app.connections.set_paused(site, true).await.unwrap();
    assert!(app.check_health("five".to_owned(), site).await.is_err());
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

/// Waits until the restore has ended.
async fn restored(app: &Backend, site: SiteId) -> RestoreView {
    for _ in 0..1000 {
        let now = app.backups.restore_state(site).unwrap();
        if !now.stage.is_active() {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the restore did not end");
}

/// Waits until the newest backup of the site has ended.
async fn ended(app: &Backend, site: SiteId) -> BackupView {
    for _ in 0..500 {
        let newest = app.backups.list(site).await.unwrap().swap_remove(0);
        // The history is written just before the backup stops counting as
        // running.
        if newest.state != BackupState::Running && newest.progress.is_none() {
            return newest;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the backup did not end");
}

fn backup_files(computer: &Computer) -> usize {
    let folder = computer.folder.path().join("backups");
    std::fs::read_dir(folder).map_or(0, |sites| {
        sites
            .map(|site| std::fs::read_dir(site.unwrap().path()).unwrap().count())
            .sum()
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_is_encrypted_checked_and_can_be_exported_and_deleted() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;

    // Nobody can open a backup later without this code.
    let error = app.start_backup(site, StartedBy::Hand).await.unwrap_err();
    assert!(error.message.contains("recovery code"));
    let code = app.backups.recovery_code().await.unwrap();
    assert!(!code.is_saved);
    app.backups.recovery_code_was_saved().await.unwrap();

    let id = app.start_backup(site, StartedBy::Hand).await.unwrap();
    let done = ended(&app, site).await;
    assert_eq!((done.id, done.state), (id, BackupState::Complete));
    assert_eq!((done.files, done.changed_files), (1, 2));
    assert_eq!(done.wordpress_version.as_deref(), Some("7.0"));
    assert_eq!(done.plugins, Some(1));
    assert!(done.size > 0 && done.ended_at.is_some() && !done.is_missing);
    assert!(!contains_secret(computer.folder.path()));
    assert!(!contains(computer.folder.path(), code.code.as_bytes()));

    // On another computer, the file and the code are enough.
    let other = Computer::new();
    let elsewhere = other.start().await;
    let file = app.backups.file(id).await.unwrap();
    let target = other.folder.path().join("copy.zip");
    let save = async |code: Option<&str>| {
        elsewhere
            .save_backup_as_zip("zip".to_owned(), &file, code, &target)
            .await
    };
    let error = save(None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::CredentialNotFound);
    assert!(save(Some("no code")).await.is_err());
    assert!(!target.exists());
    let name = elsewhere.backups.zip_name(&file, Some(&code.code)).await;
    assert!(name.unwrap().starts_with("a 20"));
    save(Some(&code.code)).await.unwrap();
    assert!(target.exists());

    // Removing the site leaves its backups alone.
    app.connections.remove_site(site).await.unwrap();
    assert_eq!(backup_files(&computer), 1);
    app.backups.delete(id).await.unwrap();
    assert_eq!(backup_files(&computer), 0);
    assert!(app.backups.list(site).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_that_fails_stays_in_the_history_without_a_file() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    app.backups.recovery_code().await.unwrap();
    app.backups.recovery_code_was_saved().await.unwrap();
    assert!(php_version(&app, site).await.is_ok());

    computer.ssh.set_answer(SiteBackup::ID, json!("nonsense"));
    app.start_backup(site, StartedBy::Hand).await.unwrap();
    let failed = ended(&app, site).await;
    assert_eq!(failed.state, BackupState::Failed);
    assert!(failed.problem.unwrap().contains("doesn't understand"));
    assert_eq!(backup_files(&computer), 0);

    // While one runs, nothing else changes the site, and it can be cancelled.
    computer.ssh.set_delay(Duration::from_secs(20));
    let id = app.start_backup(site, StartedBy::Hand).await.unwrap();
    assert!(app.start_backup(site, StartedBy::Hand).await.is_err());
    assert!(app.backups.is_running());
    assert!(app.backups.delete(id).await.is_err());
    app.backups.cancel(id);
    let cancelled = ended(&app, site).await;
    assert_eq!(cancelled.state, BackupState::Cancelled);
    assert_eq!(backup_files(&computer), 0);
    assert!(!app.backups.is_running());
    assert_eq!(app.backups.list(site).await.unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_refused_while_its_site_is_copied() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    assert!(php_version(&app, site).await.is_ok());
    app.backups.recovery_code().await.unwrap();
    app.backups.recovery_code_was_saved().await.unwrap();
    computer.ssh.set_delay(Duration::from_secs(1));
    app.start_backup(site, StartedBy::Hand).await.unwrap();
    // It reads the versions and the plugins first, and makes the file.
    let copies = || computer.ssh.begun().contains(&SiteBackup::ID);
    for _ in 0..2000 {
        if copies() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(copies());

    let change = async || {
        let input = json!({ "files": ["a/a.php"], "all": false });
        let id = PluginsDeactivate::ID;
        let token = app.confirm(site, &id, input.clone()).unwrap();
        let outcome = app.run("c".to_owned(), site, id, input, Some(token)).await;
        outcome.unwrap().result.map_err(|error| error.code)
    };
    assert_eq!(change().await, Err(ErrorCode::PolicyBlocked));
    assert!(php_version(&app, site).await.is_ok(), "reading still works");
    assert_eq!(ended(&app, site).await.state, BackupState::Complete);
    assert!(change().await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_that_was_cut_off_is_tidied_up_at_the_next_start() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    app.backups.recovery_code().await.unwrap();
    app.backups.recovery_code_was_saved().await.unwrap();
    computer.ssh.set_delay(Duration::from_millis(300));
    app.start_backup(site, StartedBy::Hand).await.unwrap();
    // Several slow steps come first, and the computer may be busy.
    for _ in 0..2000 {
        if backup_files(&computer) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(backup_files(&computer), 1);

    // As if the computer lost its power.
    app.make_way();
    let app = computer.start().await;
    let cut = app.backups.list(site).await.unwrap().swap_remove(0);
    assert_eq!(cut.state, BackupState::Failed);
    assert!(cut.problem.unwrap().contains("was closed"));
    assert_eq!(backup_files(&computer), 0);
}

async fn ready_for_backups(app: &Backend) {
    app.backups.recovery_code().await.unwrap();
    app.backups.recovery_code_was_saved().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_site_follows_the_settings_for_all_or_its_own() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    let (other, _) = add(&app, "b", &computer.ssh).await;
    ready_for_backups(&app).await;

    let with = |keep, scope| BackupSettings {
        keep,
        scope,
        ..BackupSettings::default()
    };
    let shared = with(3, BackupScope::Everything);
    app.backups.set_settings(None, shared).await.unwrap();
    let own = with(1, BackupScope::Database);
    app.backups.set_settings(Some(site), own).await.unwrap();
    let seen = async |site| app.backups.settings(site).await.unwrap();
    assert!(seen(Some(site)).await.is_own);
    assert!(!seen(Some(other)).await.is_own);
    assert_eq!(seen(Some(other)).await.settings.keep, 3);
    let wrong = with(0, BackupScope::Database);
    assert!(app.backups.set_settings(None, wrong).await.is_err());

    // Only the newest stays, and the one that the user keeps.
    let mut last = Vec::new();
    for round in 0..3 {
        let id = app.start_backup(site, StartedBy::Hand).await.unwrap();
        let done = ended(&app, site).await;
        assert_eq!(
            (done.state, done.scope),
            (BackupState::Complete, BackupScope::Database)
        );
        if round == 0 {
            app.backups.keep(id, true).await.unwrap();
        }
        last.push(id);
    }
    let left: Vec<_> = app.backups.list(site).await.unwrap();
    let left: Vec<_> = left.iter().map(|backup| backup.id).collect();
    assert_eq!(left, [last[2], last[0]]);
    assert_eq!(backup_files(&computer), 2);
    let used = seen(Some(site)).await.used;
    assert!(used > 0);
    assert_eq!(seen(None).await.used, used);
    assert_eq!(seen(Some(other)).await.used, 0);

    // A copy of the database doesn't push the only copy of the files out.
    let everything = with(1, BackupScope::Everything);
    app.backups
        .set_settings(Some(site), everything)
        .await
        .unwrap();
    app.start_backup(site, StartedBy::Hand).await.unwrap();
    ended(&app, site).await;
    assert_eq!(app.backups.list(site).await.unwrap().len(), 3);

    app.backups.share_settings(site).await.unwrap();
    assert_eq!(seen(Some(site)).await.settings.keep, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_on_a_missing_disk_fails_and_creates_nothing() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    ready_for_backups(&app).await;
    let disk = tempfile::tempdir().unwrap();
    let folder = disk.path().join("my backups");
    let choose = async || app.backups.set_folder(None, Some(folder.clone())).await;
    assert!(choose().await.is_err());
    std::fs::create_dir(&folder).unwrap();
    choose().await.unwrap();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);

    app.start_backup(site, StartedBy::Hand).await.unwrap();
    assert_eq!(ended(&app, site).await.state, BackupState::Complete);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    assert_eq!(backup_files(&computer), 0);

    std::fs::rename(&folder, disk.path().join("away")).unwrap();
    assert_eq!(app.backups.settings(None).await.unwrap().free, None);
    app.start_backup(site, StartedBy::Hand).await.unwrap();
    let failed = ended(&app, site).await;
    assert!(failed.problem.unwrap().contains("disk connected"));
    assert!(!folder.exists());
    // What is away is not deleted for being old.
    assert!(app.backups.list(site).await.unwrap()[1].is_missing);
}

#[tokio::test(flavor = "multi_thread")]
async fn scheduled_backups_start_when_their_time_has_come() {
    let computer = Computer::new();
    let app = Arc::new(computer.start().await);
    let mut sites = Vec::new();
    for name in ["a", "b", "c", "d", "e"] {
        sites.push(add(&app, name, &computer.ssh).await.0);
    }
    app.connections.set_paused(sites[4], true).await.unwrap();
    let daily = BackupSettings {
        schedule: BackupSchedule::Day { at: 0 },
        ..BackupSettings::default()
    };
    app.backups.set_settings(None, daily).await.unwrap();
    app.backups
        .set_settings(Some(sites[3]), BackupSettings::default())
        .await
        .unwrap();
    let count = async |site| app.backups.list(site).await.unwrap().len();
    let today = ZonedDateTime::now();
    let tomorrow = &today + 24.hours();

    // Nothing was missed, because the schedule is new.
    app.backups.start_due(&today).await.unwrap();
    assert_eq!(count(sites[0]).await, 0);
    // Nobody saved the code yet.
    app.backups.recovery_code().await.unwrap();
    app.backups.start_due(&tomorrow).await.unwrap();
    assert_eq!(count(sites[0]).await, 0);

    app.backups.recovery_code_was_saved().await.unwrap();
    app.backups.start_due(&tomorrow).await.unwrap();
    for &site in &sites[..3] {
        let done = ended(&app, site).await;
        assert_eq!(done.state, BackupState::Complete);
        assert_eq!(done.started_by, StartedBy::Schedule);
    }
    // By hand only, and paused.
    for site in [sites[3], sites[4]] {
        assert_eq!(count(site).await, 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_can_wait_for_its_backup() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    ready_for_backups(&app).await;
    let overview = async || app.backups.overview().await.unwrap().swap_remove(0);
    let seen = overview().await;
    assert_eq!((seen.site, seen.last_at), (site, None));
    assert!(seen.before_update);

    let mut outcomes = app.backups.outcomes();
    let id = app.start_backup(site, StartedBy::Update).await.unwrap();
    app.backups.wait(id).await.unwrap();
    assert!(outcomes.try_recv().is_ok());
    let done = app.backups.list(site).await.unwrap().swap_remove(0);
    assert_eq!(done.started_by, StartedBy::Update);
    assert_eq!(overview().await.last_at, Some(done.started_at));
    // The site is free for its update at once.
    let input = json!({ "files": ["a/a.php"], "all": false });
    let change = PluginsDeactivate::ID;
    let token = app.confirm(site, &change, input.clone()).unwrap();
    let outcome = app.run("c".to_owned(), site, change, input, Some(token));
    assert!(outcome.await.unwrap().result.is_ok());

    computer.ssh.set_answer(SiteBackup::ID, json!("nonsense"));
    let id = app.start_backup(site, StartedBy::Update).await.unwrap();
    let error = app.backups.wait(id).await.unwrap_err();
    assert!(error.message.contains("doesn't understand"));
    assert_eq!(overview().await.last_at, Some(done.started_at));

    computer.ssh.set_delay(Duration::from_secs(20));
    let id = app.start_backup(site, StartedBy::Update).await.unwrap();
    app.backups.cancel(id);
    let error = app.backups.wait(id).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled);

    let settings = BackupSettings {
        before_update: false,
        ..BackupSettings::default()
    };
    app.backups.set_settings(None, settings).await.unwrap();
    assert!(!overview().await.before_update);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restore_backs_the_site_up_first_and_puts_the_backup_back() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    app.backups.recovery_code().await.unwrap();
    app.backups.recovery_code_was_saved().await.unwrap();
    // Even when only one may stay, the backup that is restored does.
    let settings = BackupSettings {
        keep: 1,
        ..BackupSettings::default()
    };
    app.backups.set_settings(None, settings).await.unwrap();
    let old = app.start_backup(site, StartedBy::Hand).await.unwrap();
    assert_eq!(ended(&app, site).await.state, BackupState::Complete);
    let original = computer.ssh.backup();
    let later = vec![(BackupPart::Database, b"-- later".to_vec())];
    let _ = computer.ssh.clone().with_backup(later.clone());

    for wrong in ["", "A", "a site"] {
        assert!(app.restore_backup(old, wrong).await.is_err(), "{wrong}");
    }
    assert!(app.backups.restore_state(site).is_none());
    app.restore_backup(old, " a ").await.unwrap();
    assert!(app.restore_backup(old, "a").await.is_err());
    assert!(app.start_backup(site, StartedBy::Hand).await.is_err());
    assert!(app.backups.delete(old).await.is_err());
    assert!(app.backups.is_running());
    let done = restored(&app, site).await;
    assert_eq!((done.backup, done.stage), (old, RestoreStage::Done));
    // The site's own problem is no failure of the restore.
    assert_eq!(done.problem.as_deref(), Some("It broke."));
    assert_eq!(computer.ssh.backup(), original);
    assert!(!app.backups.is_running());

    // The way back.
    let list = app.backups.list(site).await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].started_by, StartedBy::Restore);
    app.restore_backup(list[0].id, "a").await.unwrap();
    assert_eq!(restored(&app, site).await.stage, RestoreStage::Done);
    assert_eq!(computer.ssh.backup(), later);
    app.backups.stop_restore(site);
    assert!(app.backups.restore_state(site).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_restored_without_a_fresh_backup_or_after_a_cancel() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    app.backups.recovery_code().await.unwrap();
    app.backups.recovery_code_was_saved().await.unwrap();
    let old = app.start_backup(site, StartedBy::Hand).await.unwrap();
    assert_eq!(ended(&app, site).await.state, BackupState::Complete);
    let restores = || {
        let runs = computer.ssh.runs();
        runs.iter().filter(|(id, _)| *id == SiteRestore::ID).count()
    };

    computer.ssh.set_delay(Duration::from_millis(300));
    app.restore_backup(old, "a").await.unwrap();
    app.backups.stop_restore(site);
    assert_eq!(restored(&app, site).await.stage, RestoreStage::Cancelled);
    computer.ssh.set_delay(Duration::ZERO);

    computer.ssh.set_answer(SiteBackup::ID, json!("nonsense"));
    app.restore_backup(old, "a").await.unwrap();
    let failed = restored(&app, site).await;
    assert_eq!(failed.stage, RestoreStage::Failed);
    assert!(failed.problem.unwrap().contains("didn't restore it"));

    // A damaged file ends it before anything else.
    let file = app.backups.file(old).await.unwrap();
    let mut bytes = std::fs::read(&file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&file, bytes).unwrap();
    let before = app.backups.list(site).await.unwrap().len();
    app.restore_backup(old, "a").await.unwrap();
    let failed = restored(&app, site).await;
    assert!(failed.problem.unwrap().contains("damaged"));
    assert_eq!(app.backups.list(site).await.unwrap().len(), before);
    assert_eq!(restores(), 0);
}

/// A home page that works.
async fn home_page() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 4096]).await;
            let page = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nHello";
            let _ = stream.write_all(page).await;
        }
    });
    address
}

/// An archive of `wp-content` with one plugin.
fn files_with_a_plugin() -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(3);
    header.set_mode(0o644);
    archive
        .append_data(&mut header, "./plugins/a/a.php", &b"old"[..])
        .unwrap();
    archive.into_inner().unwrap()
}

fn updates(names: &[&str]) -> Vec<UpdateItem> {
    let item = |name: &&str| UpdateItem {
        kind: UpdateKind::Plugin,
        name: format!("{name}/{name}.php"),
        label: (*name).to_owned(),
        from: "1".to_owned(),
        to: "2".to_owned(),
        state: UpdateState::Waiting,
        message: None,
    };
    names.iter().map(item).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn several_updates_share_one_backup_and_end_at_a_broken_site() {
    let computer = Computer::new();
    let app = computer.start().await;
    let (site, _) = add(&app, "a", &computer.ssh).await;
    let details = SiteDetails {
        name: "a".to_owned(),
        url: home_page().await,
        environment: Environment::Production,
        linked_site: None,
        category: None,
        tags: Vec::new(),
    };
    app.connections.update_site(site, details).await.unwrap();
    ready_for_backups(&app).await;
    let updated = || {
        let runs = computer.ssh.runs();
        runs.iter()
            .filter(|(id, _)| *id == PluginsUpdate::ID)
            .count()
    };

    // It was broken before.
    app.start_updates(site, updates(&["a", "b"])).unwrap();
    let run = app.updates.wait(site).await.unwrap();
    assert_eq!(run.stage, UpdateRunStage::Failed);
    assert!(run.problem.unwrap().contains("It broke."));
    assert_eq!(run.items[0].state, UpdateState::NotStarted);
    assert!(app.backups.list(site).await.unwrap().is_empty());

    computer
        .ssh
        .set_answer(SiteCheck::ID, json!({ "problem": null }));
    app.start_updates(site, updates(&["a", "b"])).unwrap();
    // The site belongs to the run until it has ended.
    assert!(app.start_updates(site, updates(&["a"])).is_err());
    assert!(app.start_backup(site, StartedBy::Hand).await.is_err());
    let run = app.updates.wait(site).await.unwrap();
    assert_eq!((run.stage, run.problem), (UpdateRunStage::Done, None));
    assert!(run.items.iter().all(|item| item.state == UpdateState::Done));
    assert_eq!(updated(), 2);
    let backups = app.backups.list(site).await.unwrap();
    assert_eq!(backups.len(), 1);
    assert_eq!(backups[0].started_by, StartedBy::Update);
    // The lists know what is there now.
    assert!(app.software().await.unwrap()[0].plugins.is_some());

    // An update breaks the site, so the next one never starts. Only the first
    // is in the backup.
    let check = |problem: serde_json::Value| (SiteCheck::ID, json!({ "problem": problem }));
    for (name, state, says) in [
        ("a", UpdateState::PutBack, "the site works again"),
        ("b", UpdateState::Unsure, "The backup doesn't have it."),
    ] {
        let (operation, broken) = check(json!("It broke."));
        computer
            .ssh
            .set_answer_after(PluginsUpdate::ID, operation, broken);
        let (operation, works) = check(json!(null));
        computer
            .ssh
            .set_answer_after(PluginsPutBack::ID, operation, works);
        app.start_updates(site, updates(&[name, "c"])).unwrap();
        let run = app.updates.wait(site).await.unwrap();
        assert_eq!(run.stage, UpdateRunStage::Failed);
        let problem = run.problem.unwrap();
        assert!(problem.contains("since the update of"), "{problem}");
        assert!(problem.contains(says), "{problem}");
        let states: Vec<_> = run.items.iter().map(|item| item.state).collect();
        assert_eq!(states, [state, UpdateState::NotStarted]);
        let (operation, works) = check(json!(null));
        computer.ssh.set_answer(operation, works);
    }
    assert_eq!(updated(), 4);

    // Stopped before it began.
    app.start_updates(site, updates(&["a"])).unwrap();
    app.updates.stop(site);
    let run = app.updates.wait(site).await.unwrap();
    assert_eq!(run.stage, UpdateRunStage::Stopped);
    assert_eq!(run.items[0].state, UpdateState::NotStarted);

    // Without a good backup, nothing is updated.
    computer.ssh.set_answer(SiteBackup::ID, json!("nonsense"));
    app.start_updates(site, updates(&["a"])).unwrap();
    let run = app.updates.wait(site).await.unwrap();
    assert_eq!(run.stage, UpdateRunStage::Failed);
    assert!(run.problem.unwrap().contains("couldn't be backed up"));
    assert_eq!(updated(), 4);

    // WordPress goes last, and only usable names go to a server.
    let mut wrong = updates(&["a", "b"]);
    wrong[0].kind = UpdateKind::Wordpress;
    assert!(app.start_updates(site, wrong).is_err());
    assert!(app.start_updates(site, updates(&["--all"])).is_err());
    assert!(app.start_updates(site, Vec::new()).is_err());
}

fn daily() -> UpdateSettings {
    UpdateSettings {
        schedule: BackupSchedule::Day { at: 0 },
        ..UpdateSettings::default()
    }
}

/// A site that works and has an update of plugin `a`.
async fn site_with_an_update(app: &Backend, computer: &Computer, name: &str) -> SiteId {
    let (site, _) = add(app, name, &computer.ssh).await;
    let details = SiteDetails {
        name: name.to_owned(),
        url: home_page().await,
        environment: Environment::Production,
        linked_site: None,
        category: None,
        tags: Vec::new(),
    };
    app.connections.update_site(site, details).await.unwrap();
    computer
        .ssh
        .set_answer(SiteCheck::ID, json!({ "problem": null }));
    has_update(computer, json!("2"));
    site
}

fn has_update(computer: &Computer, update: serde_json::Value) {
    let plugin = json!({
        "file": "a/a.php", "name": "A", "version": "1", "active": true, "update": update
    });
    let plugins = json!({ "plugins": [plugin] });
    computer.ssh.set_answer(PluginsList::ID, plugins);
}

#[tokio::test(flavor = "multi_thread")]
async fn sites_are_updated_by_themselves_only_as_the_user_agreed() {
    let computer = Computer::new();
    let app = computer.start().await;
    let mut sites = Vec::new();
    for name in ["a", "b", "c"] {
        sites.push(site_with_an_update(&app, &computer, name).await);
    }
    let [covered, paused, other] = sites[..] else {
        unreachable!()
    };
    app.connections.set_paused(paused, true).await.unwrap();
    let runs = async |site| app.updates.history(site).await.unwrap();
    let today = ZonedDateTime::now();
    let day = |days: i64| &today + (24 * days).hours();

    // Off at first, and a list alone doesn't switch it on.
    let all = UpdateSettings::default();
    app.updates.set_shared(all, sites.clone()).await.unwrap();
    app.updates.start_due(&day(1)).await.unwrap();
    assert!(runs(covered).await.is_empty());

    app.updates
        .set_shared(daily(), vec![covered, paused])
        .await
        .unwrap();
    let wrong = UpdateSettings {
        schedule: BackupSchedule::Day { at: 1440 },
        ..daily()
    };
    assert!(app.updates.set_shared(wrong, sites.clone()).await.is_err());
    // Nothing was missed, because the schedule is new.
    app.updates.start_due(&today).await.unwrap();
    // Nobody saved the code yet, so no backup could be opened.
    app.updates.start_due(&day(1)).await.unwrap();
    assert!(runs(covered).await.is_empty());

    ready_for_backups(&app).await;
    app.connections.disconnect(covered);
    app.updates.start_due(&day(1)).await.unwrap();
    let run = app.updates.wait(covered).await.unwrap();
    assert_eq!((run.stage, run.problem), (UpdateRunStage::Done, None));
    assert_eq!(run.by, UpdatedBy::Schedule);
    assert_eq!(run.items.len(), 1);
    assert_eq!(run.items[0].state, UpdateState::Done);
    assert_eq!(runs(covered).await[0].id, run.id);
    assert_eq!(app.backups.list(covered).await.unwrap().len(), 1);
    for site in [paused, other] {
        assert!(runs(site).await.is_empty());
    }

    // Once for each planned time.
    let view = async |site| {
        let all = app.updates.overview().await.unwrap();
        all.into_iter().find(|one| one.site == site).unwrap()
    };
    assert!(view(covered).await.can_put_back);
    assert!(!view(other).await.is_covered);
    assert_eq!(view(other).await.schedule, BackupSchedule::Never);

    // A site can have its own settings, and be taken out.
    let own = UpdateSettings {
        never: vec![LeftOut {
            kind: UpdateKind::Plugin,
            name: "a/a.php".to_owned(),
            label: "A".to_owned(),
        }],
        ..daily()
    };
    app.updates.set_own(other, Some(own), true).await.unwrap();
    assert!(app.updates.settings(Some(other)).await.unwrap().is_own);
    app.updates.start_due(&day(2)).await.unwrap();
    // Nothing is left to update, so there is no backup either.
    let run = app.updates.wait(other).await.unwrap();
    assert_eq!(run.stage, UpdateRunStage::Done);
    assert!(run.items.is_empty());
    assert!(app.backups.list(other).await.unwrap().is_empty());
    app.updates.set_own(other, None, false).await.unwrap();
    assert!(!app.updates.settings(Some(other)).await.unwrap().is_own);
    assert!(!view(other).await.is_covered);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_an_update_breaks_a_site_it_waits_for_the_user() {
    let computer = Computer::new();
    let app = computer.start().await;
    let site = site_with_an_update(&app, &computer, "a").await;
    ready_for_backups(&app).await;
    app.updates.set_shared(daily(), vec![site]).await.unwrap();
    let day = |days: i64| ZonedDateTime::now() + (24 * days).hours();
    let check = |problem: serde_json::Value| json!({ "problem": problem });
    computer
        .ssh
        .set_answer_after(PluginsUpdate::ID, SiteCheck::ID, check(json!("It broke.")));
    computer
        .ssh
        .set_answer_after(PluginsPutBack::ID, SiteCheck::ID, check(json!(null)));
    app.updates.start_due(&day(1)).await.unwrap();
    let run = app.updates.wait(site).await.unwrap();
    assert_eq!(run.items[0].state, UpdateState::PutBack);

    let stopped = async || app.updates.overview().await.unwrap()[0].stopped.clone();
    assert!(stopped().await.unwrap().contains("the site works again"));
    let count = async || app.updates.history(site).await.unwrap().len();
    app.updates.start_due(&day(2)).await.unwrap();
    assert_eq!(count().await, 1);

    // The user looked. The version that broke the site still isn't tried.
    app.updates.go_on(site).await.unwrap();
    assert_eq!(stopped().await, None);
    app.updates.start_due(&day(3)).await.unwrap();
    let run = app.updates.wait(site).await.unwrap();
    assert_eq!((run.stage, run.items), (UpdateRunStage::Done, Vec::new()));

    // WPKeep is closed during the next one.
    computer.ssh.set_delay(Duration::from_millis(600));
    app.start_updates(site, updates(&["a", "b"])).unwrap();
    for _ in 0..1000 {
        let runs = app.updates.list();
        if runs[0].items[0].state == UpdateState::Working {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Until the run has written that down.
    tokio::time::sleep(Duration::from_millis(100)).await;
    app.make_way();
    let app = computer.start().await;
    let cut = app.updates.history(site).await.unwrap().swap_remove(0);
    assert_eq!(cut.stage, UpdateRunStage::Failed);
    let states: Vec<_> = cut.items.iter().map(|item| item.state).collect();
    assert_eq!(states, [UpdateState::Unsure, UpdateState::NotStarted]);
    let stopped = app.updates.overview().await.unwrap()[0].stopped.clone();
    assert!(
        stopped
            .unwrap()
            .contains("was closed during the update of a")
    );
}
