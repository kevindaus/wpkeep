//! Alone in its own file, because log capture is unreliable while other tests
//! run in the same process.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

use wpkeep_core::contracts::{
    AdapterKind, Authentication, CredentialKind, CredentialStore, Environment, ProfileId, Purpose,
    SecretBytes, Site, SiteId, SitePolicy, SiteStore,
};
use wpkeep_infra::{Database, EncryptedCredentials, PassphraseVault};
use wpkeep_testkit::SECRET_MARKER;

fn secret(text: &str) -> SecretBytes {
    SecretBytes::new(format!("{SECRET_MARKER}-{text}").into_bytes())
}

fn files_contain(folder: &Path, text: &str) -> bool {
    fs::read_dir(folder).unwrap().any(|file| {
        let bytes = fs::read(file.unwrap().path()).unwrap();
        bytes
            .windows(text.len())
            .any(|window| window == text.as_bytes())
    })
}

#[tokio::test]
async fn no_secret_reaches_the_disk_or_the_log() {
    let folder = tempfile::tempdir().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let writer = {
        let log = log.clone();
        move || LogWriter(log.clone())
    };
    let _logging = tracing::subscriber::set_default(wpkeep_infra::logging::subscriber(writer));

    let database = Database::open(&folder.path().join("wpkeep.db")).unwrap();
    let vault = Arc::new(PassphraseVault::new(database.clone()));
    vault.unlock(secret("passphrase")).await.unwrap();
    let credentials = EncryptedCredentials::new(database.clone(), vault);
    let site = Site {
        id: SiteId::random(),
        name: "findable-site-name".to_owned(),
        url: "https://example.com".to_owned(),
        environment: Environment::Production,
        linked_site: None,
        category: None,
        tags: Vec::new(),
        identity: None,
        adapter_order: Vec::new(),
        policy: SitePolicy::default_for(Environment::Production),
        paused: false,
    };
    database.save_site(&site).await.unwrap();
    let credential = credentials
        .add(site.id, CredentialKind::Password, secret("password"))
        .await
        .unwrap();
    credentials
        .replace(
            site.id,
            credential,
            CredentialKind::SshPrivateKey,
            secret("newer"),
        )
        .await
        .unwrap();
    credentials.save_own_key(secret("own-key")).await.unwrap();
    let error = credentials
        .lease(
            credential,
            &Purpose {
                site_id: SiteId::random(),
                profile_id: ProfileId::random(),
                adapter: AdapterKind::SSH,
            },
        )
        .await
        .unwrap_err();

    assert!(
        files_contain(folder.path(), "findable-site-name"),
        "the search itself must work"
    );
    assert!(!files_contain(folder.path(), SECRET_MARKER));
    assert!(!format!("{error:?}").contains(SECRET_MARKER));

    let log = String::from_utf8(log.lock().unwrap().clone()).unwrap();
    assert!(log.contains("credential requested for another site"));
    assert!(!log.contains(SECRET_MARKER));
}

#[derive(Clone)]
struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
