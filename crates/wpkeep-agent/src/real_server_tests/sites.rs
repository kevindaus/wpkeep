//! The way the app uses agents, with its real database and credentials.

use wpkeep_core::{
    connections::{ConnectionManager, Services, SiteDetails},
    contracts::{AgentBundle, Environment},
};
use wpkeep_infra::{Database, EncryptedCredentials};
use wpkeep_sftp::SftpAdapter;
use wpkeep_testkit::FakeVault;

use super::*;
use crate::{
    SiteAgents, new_key,
    release::tests::code_with,
    settings::{MADE, NEXT},
};

struct App {
    connections: Arc<ConnectionManager>,
    credentials: Arc<EncryptedCredentials>,
    agents: SiteAgents,
    host_keys: Arc<HostKeys>,
    site: SiteId,
    _folder: tempfile::TempDir,
}

impl App {
    async fn new(target: &Target) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("wpkeep.db")).unwrap();
        let credentials = Arc::new(EncryptedCredentials::new(
            database.clone(),
            Arc::new(FakeVault::default()),
        ));
        let host_keys = Arc::new(HostKeys::new(Arc::new(database.clone())));
        let connections = ConnectionManager::load(Services {
            store: Arc::new(database),
            credentials: credentials.clone(),
            authentication: credentials.clone(),
            adapters: vec![
                Arc::new(SshAdapter::new(host_keys.clone())),
                Arc::new(SftpAdapter::new(host_keys.clone())),
                Arc::new(AgentAdapter::new(target.client.clone())),
            ],
        });
        let connections = Arc::new(connections.await.unwrap());
        let details = SiteDetails {
            name: "Test".to_owned(),
            url: target.site.clone(),
            environment: Environment::Production,
            linked_site: None,
            category: None,
            tags: Vec::new(),
        };
        let site = connections.add_site(details).await.unwrap().id;
        Self {
            agents: SiteAgents::new(
                target.client.clone(),
                connections.clone(),
                credentials.clone(),
                credentials.clone(),
                Some(updates::release("1.0.1", |_| {})),
            ),
            connections,
            credentials,
            host_keys,
            site,
            _folder: folder,
        }
    }

    fn agent(&self) -> Option<ConnectionProfile> {
        let profiles = self.connections.site(self.site).unwrap().profiles;
        profiles.into_iter().find(|p| p.kind == AdapterKind::AGENT)
    }

    fn id(&self) -> ProfileId {
        self.agent().unwrap().id
    }

    async fn read(&self) -> Result<PluginsListOutput> {
        let session = self.connections.session(self.id(), None).await?;
        let output = session.run(&PluginsList::ID, json!({}), &context()).await?;
        Ok(serde_json::from_value(output).unwrap())
    }

    /// As if WPKeep had made the key long ago.
    async fn grow_old(&self, next: Option<CredentialRef>) {
        let mut settings = self.agent().unwrap().settings;
        settings.insert(MADE.to_owned(), (now() - 91 * 86_400).to_string());
        if let Some(next) = next {
            settings.insert(NEXT.to_owned(), next.to_string());
        }
        self.connections
            .note_settings(self.id(), settings)
            .await
            .unwrap();
    }

    /// As if the website had stopped answering.
    async fn lose_reach(&self, target: &Target) {
        let mut settings = self.agent().unwrap().settings;
        let there = settings["url"].clone();
        let nowhere = there.replace(target.site.trim_end_matches('/'), "https://localhost:9");
        assert_ne!(there, nowhere);
        settings.insert("url".to_owned(), nowhere);
        self.connections
            .note_settings(self.id(), settings)
            .await
            .unwrap();
    }

    async fn stage(&self, secret: SecretBytes) -> CredentialRef {
        use wpkeep_core::contracts::CredentialStore as _;
        self.credentials
            .add(self.site, CredentialKind::AgentSigningKey, secret)
            .await
            .unwrap()
    }

    /// Whether the credential is still stored.
    async fn has(&self, credential: CredentialRef) -> bool {
        use wpkeep_core::contracts::{Authentication as _, Purpose};
        let purpose = Purpose {
            site_id: self.site,
            profile_id: self.id(),
            adapter: AdapterKind::AGENT,
        };
        self.credentials.signer(credential, &purpose).await.is_ok()
    }
}

/// Does what the user does with the ZIP file, with a pretend maker.
fn upload(target: &Target, mut bundle: AgentBundle) -> NewAgent {
    for (file, text) in code_with("1.0.0", &[&updates::maker(), &updates::spare()]) {
        bundle.files.insert(file, text.into_bytes());
    }
    let agent = NewAgent {
        bundle,
        key: SecretBytes::new(Vec::new()),
    };
    target.unpack(&agent, true);
    agent
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_works_with_the_app_by_hand() {
    let mut running = tokio::task::JoinSet::new();
    for target in targets() {
        running.spawn(async move { by_hand(&target).await });
    }
    running.join_all().await;
}

async fn by_hand(target: &Target) {
    let name = &target.name;
    let app = App::new(target).await;

    // The first one is lost, and another takes its place.
    app.agents.make(app.site, &target.site).await.unwrap();
    let (lost, lost_key) = (app.id(), app.agent().unwrap().credential.unwrap());
    let error = app.agents.check(lost).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidResponse, "{name}: {error}");
    let bundle = app.agents.make(app.site, &target.site).await.unwrap();
    assert_ne!(app.id(), lost);
    assert!(!app.has(lost_key).await);
    let agent = upload(target, bundle);

    let id = app.id();
    let unpaired = app.connections.test_profile(id).await.unwrap_err();
    assert_eq!(unpaired.code, ErrorCode::NotGranted);
    let too_early = app.agents.confirm(id).await.unwrap_err();
    assert_eq!(too_early.code, ErrorCode::InvalidInput);
    let found = app.agents.check(id).await.unwrap();
    assert_eq!((found.site.name.as_str(), found.instead_of), ("Test", None));
    app.agents.confirm(id).await.unwrap();
    assert!(!app.read().await.unwrap().plugins.is_empty(), "{name}");
    let known = app.connections.site(app.site).unwrap().site.identity;
    assert_eq!(known, Some(found.site.identity));
    let another = app.agents.make(app.site, &target.site).await;
    assert_eq!(another.unwrap_err().code, ErrorCode::InvalidInput);

    let about = app.agents.about(id).await.unwrap();
    assert_eq!(about.folder, agent.bundle.folder);
    assert_eq!(
        (about.version.as_str(), about.update.as_deref()),
        ("1.0.0", Some("1.0.1"))
    );
    app.agents.update(id).await.unwrap();
    let about = app.agents.about(id).await.unwrap();
    assert_eq!((about.version.as_str(), about.update), ("1.0.1", None));

    new_keys(&app, name).await;

    let removed = app.agents.remove(id, false).await.unwrap();
    assert_eq!(removed.folder, agent.bundle.folder);
    assert!(removed.is_gone && !target.folder(&agent).exists(), "{name}");
    assert!(app.agent().is_none());
}

async fn new_keys(app: &App, name: &str) {
    let key = || app.agent().unwrap().credential.unwrap();
    let first = key();
    drop(app.agents.ready(app.site).await);
    assert_eq!(key(), first, "{name}: it is still new");

    app.grow_old(None).await;
    drop(app.agents.ready(app.site).await);
    let second = key();
    assert_ne!(second, first, "{name}");
    assert!(!app.has(first).await);
    let settings = app.agent().unwrap().settings;
    assert!(!settings.contains_key(NEXT));
    assert!(settings[MADE].parse::<i64>().unwrap() > now() - 60);
    app.read().await.unwrap();

    // WPKeep stopped before the agent heard of the new key.
    let unused = app.stage(new_key().unwrap().secret).await;
    app.grow_old(Some(unused)).await;
    drop(app.agents.ready(app.site).await);
    assert_eq!(key(), second, "{name}");
    assert!(!app.has(unused).await);
    assert!(!app.agent().unwrap().settings.contains_key(NEXT));
    app.read().await.unwrap();

    // WPKeep stopped after the agent had taken it.
    let new = new_key().unwrap();
    let used = app.stage(new.secret).await;
    app.grow_old(Some(used)).await;
    app.agents
        .replace_without_noting(app.id(), used, &new.public)
        .await
        .unwrap();
    assert_eq!(key(), second);
    assert_eq!(
        app.connections
            .test_profile(app.id())
            .await
            .unwrap_err()
            .code,
        ErrorCode::RequestRejected
    );
    drop(app.agents.ready(app.site).await);
    assert_eq!(key(), used, "{name}");
    assert!(!app.has(second).await);
    app.read().await.unwrap();
}

/// Logs in to the server with the files, as the user does.
async fn log_in(app: &App, target: &Target, kind: AdapterKind) {
    let address: std::net::SocketAddr = env::var("WPKEEP_AGENT_SSH").unwrap().parse().unwrap();
    let settings = [
        ("host", address.ip().to_string()),
        ("port", address.port().to_string()),
        ("user", "www-data".to_owned()),
        ("path", format!("/files/{}", target.name)),
    ];
    let settings = settings.map(|(name, value)| (name.to_owned(), value));
    let connections = &app.connections;
    let profile = connections
        .add_profile(app.site, kind, settings.into())
        .await
        .unwrap()
        .id;
    let key = include_bytes!("../../../wpkeep-ssh/tests/keys/ed25519").to_vec();
    let key = wpkeep_ssh::unlock_key(&SecretBytes::new(key), None).unwrap();
    connections
        .set_credential(profile, CredentialKind::SshPrivateKey, key)
        .await
        .unwrap();
    let first = connections.test_profile(profile).await.unwrap_err();
    assert_eq!(first.code, ErrorCode::HostKeyUnknown);
    let server = ServerAddress::new(&address.ip().to_string(), address.port()).unwrap();
    let shown = app.host_keys.waiting(&server).unwrap().fingerprint;
    app.host_keys.accept(&server, &shown).await.unwrap();
    connections.test_profile(profile).await.unwrap();
}

/// WPKeep puts the agent there itself, and pairs it.
async fn install_and_pair(app: &App, target: &Target) -> std::path::PathBuf {
    app.agents.install(app.site, &target.site).await.unwrap();
    let found = app.agents.check(app.id()).await.unwrap();
    assert_eq!(found.instead_of, None);
    app.agents.confirm(app.id()).await.unwrap();
    assert!(!app.read().await.unwrap().plugins.is_empty());
    let folder = app.agents.about(app.id()).await.unwrap().folder;
    Path::new(&target.files).join(folder)
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_works_with_the_app_over_ssh() {
    let targets = targets();
    let target = targets.iter().find(|t| t.name == "apache/8.1").unwrap();
    let app = App::new(target).await;
    let without = app.agents.install(app.site, &target.site).await;
    assert_eq!(without.unwrap_err().code, ErrorCode::InvalidInput);

    log_in(&app, target, AdapterKind::SSH).await;
    // The site that SSH found, and the one that the agent finds, are the same.
    let folder = install_and_pair(&app, target).await;
    let connections = &app.connections;
    let known = connections.site(app.site).unwrap().site.identity.unwrap();
    app.agents.accept_site(app.id(), &known).await.unwrap();
    let other = wpkeep_core::contracts::InstallationIdentity {
        home_url: "https://other.example.com".to_owned(),
        ..known
    };
    let refused = app.agents.accept_site(app.id(), &other).await;
    assert_eq!(refused.unwrap_err().code, ErrorCode::IdentityMismatch);

    // The agent can't be reached over HTTPS and so can't delete itself. SSH can.
    app.lose_reach(target).await;
    let removed = app.agents.remove(app.id(), false).await.unwrap();
    assert!(removed.is_gone && !folder.exists());
    assert_eq!(removed.may_be_left, None);
}

/// From a login that only transfers files to a paired agent, and back.
#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_works_with_the_app_over_sftp() {
    let targets = targets();
    for name in ["apache/8.3", "nginx/8.1"] {
        let target = targets.iter().find(|t| t.name == name).unwrap();
        let app = App::new(target).await;
        log_in(&app, target, AdapterKind::SFTP).await;
        let folder = install_and_pair(&app, target).await;
        assert!(folder.join("config.php").exists());
        let removed = app.agents.remove(app.id(), false).await.unwrap();
        assert!(removed.is_gone && !folder.exists(), "{name}");
        // The agent did it all by itself.
        assert_eq!(removed.may_be_left, None, "{name}");

        let folder = install_and_pair(&app, target).await;
        app.lose_reach(target).await;
        let removed = app.agents.remove(app.id(), false).await.unwrap();
        assert!(removed.is_gone && !folder.exists(), "{name}");
        // SFTP stays in the site's folder, and the user hears about the rest.
        let beside = folder.with_file_name("").join("..");
        let left = beside.join(removed.may_be_left.unwrap());
        assert_eq!(left.exists(), name.starts_with("nginx"), "{name}");
    }
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_that_is_out_of_reach_keeps_its_agent_until_the_user_insists() {
    let targets = targets();
    let target = &targets[0];
    let app = App::new(target).await;
    let bundle = app.agents.make(app.site, &target.site).await.unwrap();
    let agent = upload(target, bundle);
    let id = app.id();
    app.agents.check(id).await.unwrap();
    app.agents.confirm(id).await.unwrap();

    app.lose_reach(target).await;
    assert!(app.agents.remove(id, false).await.is_err());
    assert!(app.agent().is_some());
    let removed = app.agents.remove(id, true).await.unwrap();
    assert!(!removed.is_gone && target.folder(&agent).exists());
    assert!(app.agent().is_none());
}
