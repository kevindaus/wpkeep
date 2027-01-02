#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, sync::Arc};

use rusqlite::Connection;
use serde_json::json;
use time::OffsetDateTime;
use wpkeep_core::contracts::{
    AdapterKind, Authentication, ConnectionProfile, CredentialKind, CredentialRef, CredentialStore,
    CredentialVault, Environment, ErrorCode, IdentityStrength, InstallationIdentity, OperationId,
    OperationRun, ProfileId, ProfileState, Purpose, RunId, RunState, RunStore, SecretBytes, Site,
    SiteId, SitePolicy, SiteStore, VaultStatus,
};
use wpkeep_infra::{Database, EncryptedCredentials, PassphraseVault, SavedAnswer};
use wpkeep_testkit::{FakeVault, SECRET_MARKER};

fn site(name: &str) -> Site {
    Site {
        id: SiteId::random(),
        name: name.to_owned(),
        url: "https://example.com".to_owned(),
        environment: Environment::Production,
        linked_site: None,
        category: None,
        tags: Vec::new(),
        identity: Some(InstallationIdentity {
            home_url: "https://example.com".to_owned(),
            database_hash: None,
            agent_id: None,
            strength: IdentityStrength::PathOnly,
        }),
        adapter_order: vec![AdapterKind::SSH, AdapterKind::SFTP],
        policy: SitePolicy::default_for(Environment::Production),
        paused: false,
    }
}

fn profile(site: &Site, credential: Option<CredentialRef>) -> ConnectionProfile {
    ConnectionProfile {
        id: ProfileId::random(),
        site_id: site.id,
        kind: AdapterKind::SSH,
        enabled: true,
        credential,
        settings: BTreeMap::from([("host".to_owned(), "example.com".to_owned())]),
        state: ProfileState::Offline,
        last_error: Some(ErrorCode::ConnectTimeout),
        last_checked_at: Some(time::OffsetDateTime::now_utc()),
    }
}

fn purpose(site: SiteId) -> Purpose {
    Purpose {
        site_id: site,
        profile_id: ProfileId::random(),
        adapter: AdapterKind::SSH,
    }
}

fn secret(text: &str) -> SecretBytes {
    SecretBytes::new(format!("{SECRET_MARKER}-{text}").into_bytes())
}

struct Fixture {
    database: Database,
    vault: Arc<FakeVault>,
    credentials: EncryptedCredentials,
}

fn fixture() -> Fixture {
    let database = Database::in_memory().unwrap();
    let vault = Arc::new(FakeVault::default());
    Fixture {
        credentials: EncryptedCredentials::new(database.clone(), vault.clone()),
        database,
        vault,
    }
}

#[tokio::test]
async fn everything_survives_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("wpkeep.db");
    let vault = Arc::new(FakeVault::default());
    let mut staging = site("Staging");
    let production = site("Production");
    staging.linked_site = Some(production.id);

    let saved = {
        let database = Database::open(&path).unwrap();
        let credentials = EncryptedCredentials::new(database.clone(), vault.clone());
        database.save_site(&production).await.unwrap();
        database.save_site(&staging).await.unwrap();
        let credential = credentials
            .add(production.id, CredentialKind::Password, secret("one"))
            .await
            .unwrap();
        let saved = profile(&production, Some(credential));
        database.save_profile(&saved).await.unwrap();
        saved
    };

    let database = Database::open(&path).unwrap();
    let credentials = EncryptedCredentials::new(database.clone(), vault);
    assert_eq!(
        database.sites().await.unwrap(),
        [production.clone(), staging]
    );
    assert_eq!(
        database.profiles(production.id).await.unwrap(),
        std::slice::from_ref(&saved)
    );
    let lease = credentials
        .lease(saved.credential.unwrap(), &purpose(production.id))
        .await
        .unwrap();
    assert_eq!(lease.expose(), secret("one").expose());
}

#[tokio::test]
async fn categories_and_tags_are_replaced_and_leave_with_their_site() {
    let f = fixture();
    let (mut a, mut b) = (site("A"), site("B"));
    a.category = Some("RunCloud".to_owned());
    a.tags = vec!["live".to_owned(), "melbourne".to_owned()];
    b.tags = vec!["live".to_owned()];
    f.database.save_site(&a).await.unwrap();
    f.database.save_site(&b).await.unwrap();
    assert_eq!(f.database.sites().await.unwrap(), [a.clone(), b.clone()]);

    a.category = None;
    a.tags = vec!["staging".to_owned()];
    f.database.save_site(&a).await.unwrap();
    assert_eq!(f.database.sites().await.unwrap(), [a.clone(), b.clone()]);

    f.database.delete_site(a.id).await.unwrap();
    assert_eq!(f.database.sites().await.unwrap(), [b]);
    // The same site can come back only without its old tags.
    a.tags = Vec::new();
    f.database.save_site(&a).await.unwrap();
    assert!(f.database.sites().await.unwrap()[0].tags.is_empty());
}

#[tokio::test]
async fn the_newest_answer_is_kept_until_its_site_goes() {
    let f = fixture();
    let site = site("A");
    f.database.save_site(&site).await.unwrap();
    let saved = |answer: &str| SavedAnswer {
        site: site.id,
        operation: OperationId::from_static("plugins.list"),
        answer: json!({ "plugins": [answer] }),
        read_at: OffsetDateTime::now_utc(),
    };
    let (old, new) = (saved("old"), saved("new"));
    f.database.save_answer(old).await.unwrap();
    f.database.save_answer(new.clone()).await.unwrap();
    // Changing the site's name must not lose it.
    f.database.save_site(&site).await.unwrap();
    assert_eq!(
        f.database.saved_answers().await.unwrap(),
        std::slice::from_ref(&new)
    );

    f.database.delete_site(site.id).await.unwrap();
    f.database.save_answer(new).await.unwrap();
    assert_eq!(f.database.saved_answers().await.unwrap(), []);
}

#[tokio::test]
async fn an_ignored_check_belongs_to_one_site() {
    use wpkeep_core::health::Check::{ErrorsShown, LateTasks};
    let f = fixture();
    let (a, b) = (site("A"), site("B"));
    f.database.save_site(&a).await.unwrap();
    f.database.save_site(&b).await.unwrap();
    for (site, check) in [(a.id, LateTasks), (a.id, LateTasks), (b.id, ErrorsShown)] {
        f.database.ignore_check(site, check, true).await.unwrap();
    }
    f.database
        .ignore_check(b.id, LateTasks, false)
        .await
        .unwrap();
    let ignored = f.database.ignored_checks().await.unwrap();
    assert_eq!(ignored, [(a.id, LateTasks), (b.id, ErrorsShown)].into());

    f.database
        .ignore_check(b.id, ErrorsShown, false)
        .await
        .unwrap();
    f.database.delete_site(a.id).await.unwrap();
    f.database
        .ignore_check(a.id, LateTasks, true)
        .await
        .unwrap();
    assert!(f.database.ignored_checks().await.unwrap().is_empty());
}

#[tokio::test]
async fn saving_again_updates_without_losing_profiles_or_credentials() {
    let f = fixture();
    let mut site = site("Before");
    f.database.save_site(&site).await.unwrap();
    let credential = f
        .credentials
        .add(site.id, CredentialKind::Password, secret("one"))
        .await
        .unwrap();
    f.database
        .save_profile(&profile(&site, Some(credential)))
        .await
        .unwrap();

    site.name = "After".to_owned();
    f.database.save_site(&site).await.unwrap();

    assert_eq!(f.database.sites().await.unwrap()[0].name, "After");
    assert_eq!(f.database.profiles(site.id).await.unwrap().len(), 1);
    assert!(
        f.credentials
            .lease(credential, &purpose(site.id))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn one_site_cannot_use_or_change_another_sites_credential() {
    let f = fixture();
    let (a, b) = (site("A"), site("B"));
    f.database.save_site(&a).await.unwrap();
    f.database.save_site(&b).await.unwrap();
    let credential = f
        .credentials
        .add(a.id, CredentialKind::Password, secret("a"))
        .await
        .unwrap();

    let refused = [
        f.credentials
            .lease(credential, &purpose(b.id))
            .await
            .map(drop),
        f.credentials
            .replace(b.id, credential, CredentialKind::SshPrivateKey, secret("b"))
            .await,
        f.credentials.remove(b.id, credential).await,
    ];
    for result in refused {
        assert_eq!(result.unwrap_err().code, ErrorCode::CredentialScopeMismatch);
    }
    assert!(
        f.credentials
            .lease(credential, &purpose(a.id))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn an_encrypted_record_copied_to_another_place_is_unreadable() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("wpkeep.db");
    let database = Database::open(&path).unwrap();
    let credentials = EncryptedCredentials::new(database.clone(), Arc::new(FakeVault::default()));
    let (a, b) = (site("A"), site("B"));
    database.save_site(&a).await.unwrap();
    database.save_site(&b).await.unwrap();
    let mut references = Vec::new();
    for id in [a.id, a.id, b.id] {
        references.push(
            credentials
                .add(id, CredentialKind::Password, secret("x"))
                .await
                .unwrap(),
        );
    }

    // Someone edits the file: the first record overwrites the other two, one
    // on the same site and one on a different site.
    let sql = Connection::open(&path).unwrap();
    for target in &references[1..] {
        sql.execute(
            "UPDATE credentials SET (nonce, value) =
                 (SELECT nonce, value FROM credentials WHERE id = ?1) WHERE id = ?2",
            [references[0].to_string(), target.to_string()],
        )
        .unwrap();
    }

    for (site, reference) in [(a.id, references[1]), (b.id, references[2])] {
        let error = credentials
            .lease(reference, &purpose(site))
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::CredentialUnreadable);
    }
    assert!(
        credentials
            .lease(references[0], &purpose(a.id))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn removing_a_site_removes_its_key_and_leaves_others_alone() {
    let f = fixture();
    let (a, b) = (site("A"), site("B"));
    let mut references = Vec::new();
    for site in [&a, &b] {
        f.database.save_site(site).await.unwrap();
        let credential = f
            .credentials
            .add(site.id, CredentialKind::Password, secret("x"))
            .await
            .unwrap();
        f.database
            .save_profile(&profile(site, Some(credential)))
            .await
            .unwrap();
        references.push(credential);
    }

    f.credentials.remove_site(a.id).await.unwrap();
    f.database.delete_site(a.id).await.unwrap();

    assert!(!f.vault.contains(a.id));
    assert_eq!(f.database.profiles(a.id).await.unwrap(), []);
    let error = f
        .credentials
        .lease(references[0], &purpose(a.id))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::CredentialNotFound);
    assert_eq!(f.database.sites().await.unwrap(), std::slice::from_ref(&b));
    assert!(
        f.credentials
            .lease(references[1], &purpose(b.id))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_replaced_credential_keeps_its_reference() {
    let f = fixture();
    let site = site("A");
    f.database.save_site(&site).await.unwrap();
    let credential = f
        .credentials
        .add(site.id, CredentialKind::Password, secret("old"))
        .await
        .unwrap();
    f.credentials
        .replace(
            site.id,
            credential,
            CredentialKind::SshPrivateKey,
            secret("new"),
        )
        .await
        .unwrap();
    let lease = f
        .credentials
        .lease(credential, &purpose(site.id))
        .await
        .unwrap();
    assert_eq!(lease.expose(), secret("new").expose());
}

#[tokio::test]
async fn nothing_is_stored_when_the_vault_cannot_be_used() {
    let f = fixture();
    let site = site("A");
    f.database.save_site(&site).await.unwrap();
    for (status, code) in [
        (VaultStatus::Locked, ErrorCode::VaultLocked),
        (VaultStatus::Absent, ErrorCode::VaultUnavailable),
    ] {
        f.vault.set_status(status);
        let error = f
            .credentials
            .add(site.id, CredentialKind::Password, secret("x"))
            .await
            .unwrap_err();
        assert_eq!(error.code, code);
    }
    f.vault.set_status(VaultStatus::Ready);
    assert!(!f.vault.contains(site.id));
}

#[tokio::test]
async fn credentials_added_at_once_share_one_key() {
    let f = fixture();
    let site = site("A");
    f.database.save_site(&site).await.unwrap();
    let add = |text| {
        f.credentials
            .add(site.id, CredentialKind::Password, secret(text))
    };
    let (one, two, three) = tokio::join!(add("1"), add("2"), add("3"));
    for reference in [one, two, three] {
        assert!(
            f.credentials
                .lease(reference.unwrap(), &purpose(site.id))
                .await
                .is_ok()
        );
    }
}

#[tokio::test]
async fn a_passphrase_protects_keys_where_there_is_no_vault() {
    let database = Database::in_memory().unwrap();
    let vault = PassphraseVault::new(database.clone());
    let site = SiteId::random();
    assert!(!vault.is_set_up().await.unwrap());
    assert_eq!(vault.status().await, VaultStatus::Locked);
    assert_eq!(
        vault.put(site, secret("key")).await.unwrap_err().code,
        ErrorCode::VaultLocked
    );

    let short = SecretBytes::new(b"short".to_vec());
    assert_eq!(
        vault.unlock(short).await.unwrap_err().code,
        ErrorCode::InvalidInput
    );
    vault.unlock(secret("passphrase")).await.unwrap();
    vault.put(site, secret("key")).await.unwrap();

    let reopened = PassphraseVault::new(database);
    assert!(reopened.is_set_up().await.unwrap());
    let error = reopened.unlock(secret("wrong")).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::VaultLocked);
    assert_eq!(reopened.status().await, VaultStatus::Locked);

    reopened.unlock(secret("passphrase")).await.unwrap();
    assert_eq!(
        reopened.get(site).await.unwrap().expose(),
        secret("key").expose()
    );
    reopened.lock();
    assert_eq!(
        reopened.get(site).await.unwrap_err().code,
        ErrorCode::VaultLocked
    );
}

#[tokio::test]
async fn a_run_cut_off_by_a_restart_is_unknown_and_outlives_its_site() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("wpkeep.db");
    let site = site("A");
    let started = time::OffsetDateTime::now_utc();
    let run = |state, seconds| OperationRun {
        id: RunId::random(),
        site_id: site.id,
        site_name: site.name.clone(),
        operation: OperationId::from_static("plugins.list"),
        adapter: Some(AdapterKind::SSH),
        state,
        error: None,
        started_at: started + time::Duration::seconds(seconds),
        ended_at: None,
    };
    let mut finished = run(RunState::Running, 0);
    let mut cut_off = run(RunState::Running, 1);
    {
        let database = Database::open(&path).unwrap();
        database.save_site(&site).await.unwrap();
        database.save_run(&finished).await.unwrap();
        database.save_run(&cut_off).await.unwrap();
        finished.state = RunState::Failed;
        finished.error = Some(ErrorCode::ConnectionLost);
        finished.ended_at = Some(started);
        database.save_run(&finished).await.unwrap();
        database.delete_site(site.id).await.unwrap();
    }

    let database = Database::open(&path).unwrap();
    database.mark_interrupted_runs().await.unwrap();
    cut_off.state = RunState::OutcomeUnknown;
    assert_eq!(
        database.recent_runs(10).await.unwrap(),
        [cut_off.clone(), finished]
    );
    assert_eq!(database.recent_runs(1).await.unwrap(), [cut_off]);
}

#[tokio::test]
async fn wpkeeps_own_key_outlives_every_site() {
    let f = fixture();
    assert!(f.credentials.own_key().await.unwrap().is_none());
    f.credentials.save_own_key(secret("own")).await.unwrap();

    let site = site("A");
    f.database.save_site(&site).await.unwrap();
    f.credentials
        .add(site.id, CredentialKind::Password, secret("x"))
        .await
        .unwrap();
    f.credentials.remove_site(site.id).await.unwrap();
    let own = f.credentials.own_key().await.unwrap().unwrap();
    assert_eq!(own.expose(), secret("own").expose());

    f.vault.set_status(VaultStatus::Locked);
    let error = f.credentials.own_key().await.unwrap_err();
    assert_eq!(error.code, ErrorCode::VaultLocked);
    f.vault.set_status(VaultStatus::Ready);

    // Without its vault entry it is lost, and a new one can take its place.
    let no_site = "00000000-0000-0000-0000-000000000000".parse().unwrap();
    f.vault.delete(no_site).await.unwrap();
    let error = f.credentials.own_key().await.unwrap_err();
    assert_eq!(error.code, ErrorCode::CredentialUnreadable);
    f.credentials.save_own_key(secret("new")).await.unwrap();
    let own = f.credentials.own_key().await.unwrap().unwrap();
    assert_eq!(own.expose(), secret("new").expose());
}

#[tokio::test]
async fn an_agent_key_signs_and_is_never_handed_out() {
    use ed25519_dalek::{Signature, SigningKey};

    let fixture = fixture();
    let credentials = &fixture.credentials;
    let sites = [site("One"), site("Other")];
    for site in &sites {
        fixture.database.save_site(site).await.unwrap();
    }
    let [one, other] = sites.map(|site| site.id);
    let seed = [7; 32];
    let key = credentials
        .add(
            one,
            CredentialKind::AgentSigningKey,
            SecretBytes::new(seed.to_vec()),
        )
        .await
        .unwrap();

    let signer = credentials.signer(key, &purpose(one)).await.unwrap();
    let signature = signer.sign(b"text").await.unwrap();
    SigningKey::from_bytes(&seed)
        .verifying_key()
        .verify_strict(b"text", &Signature::from_slice(&signature).unwrap())
        .unwrap();

    let refused = credentials.lease(key, &purpose(one)).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::Unsupported);
    let refused = credentials
        .signer(key, &purpose(other))
        .await
        .err()
        .unwrap();
    assert_eq!(refused.code, ErrorCode::CredentialScopeMismatch);
    let password = credentials
        .add(one, CredentialKind::Password, secret("word"))
        .await
        .unwrap();
    let refused = credentials
        .signer(password, &purpose(one))
        .await
        .err()
        .unwrap();
    assert_eq!(refused.code, ErrorCode::Unsupported);
}
