//! New versions of the agent, and new keys.

use super::*;
use crate::{
    AgentRelease,
    release::{
        list_of, read_signature,
        tests::{code_with, sign},
    },
};

const EXPIRES: &str = "2099-01-01";

/// Signs the pretend releases of these tests.
pub fn maker() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

pub fn spare() -> SigningKey {
    SigningKey::from_bytes(&[8; 32])
}

/// A new version, changed as the test likes and then signed.
pub fn release(version: &str, change: impl Fn(&mut String)) -> AgentRelease {
    let mut code = code_with(version, &[&maker(), &spare()]);
    change(code.get_mut("src/start.php").unwrap());
    let list = list_of(&code, EXPIRES).unwrap();
    AgentRelease::read(&list, &sign(&list, &maker()), &code).unwrap()
}

/// A paired agent with version 1.0.0.
struct Installed<'a> {
    target: &'a Target,
    agent: NewAgent,
    settings: BTreeMap<String, String>,
    signer: TestSigner,
}

impl<'a> Installed<'a> {
    async fn new(target: &'a Target) -> Self {
        let mut agent = new_agent(OffsetDateTime::now_utc()).unwrap();
        for (file, text) in code_with("1.0.0", &[&maker(), &spare()]) {
            agent.bundle.files.insert(file, text.into_bytes());
        }
        target.unpack(&agent, true);
        let signer = TestSigner(seed(&agent));
        let place = target.place(&agent);
        let client = &target.client;
        let found = client.begin_pairing(&place, &signer, &context()).await;
        let settings = found.unwrap().settings;
        client
            .confirm_pairing(&settings, &signer, &context())
            .await
            .unwrap();
        Self {
            target,
            agent,
            settings,
            signer,
        }
    }

    async fn ask(
        &self,
        version: Option<&'static str>,
        operation: &'static str,
        input: Value,
    ) -> Result<Value> {
        let address = crate::settings::read(&self.settings).unwrap();
        let call = Call {
            input,
            ..call(operation)
        };
        self.target
            .client
            .send_to(&address, version, &self.signer, &call)
            .await
    }

    async fn version(&self) -> String {
        let status = self.ask(None, "system.status", json!({})).await.unwrap();
        status["agent_version"].as_str().unwrap().to_owned()
    }

    async fn update(&self, release: &AgentRelease) -> Result<bool> {
        self.target
            .client
            .update(&self.settings, release, &self.signer, &context())
            .await
    }

    fn has(&self, name: &str) -> bool {
        self.target.folder(&self.agent).join(name).exists()
    }

    async fn remove(&self) {
        let client = &self.target.client;
        let gone = client
            .revoke(&self.settings, &self.signer, &context())
            .await;
        assert!(gone.unwrap(), "{}", self.target.name);
        assert!(!self.has(""));
    }
}

#[tokio::test]
#[ignore = "needs tests/server/run.sh"]
async fn real_server_updates_its_agent() {
    let mut running = tokio::task::JoinSet::new();
    for target in targets() {
        running.spawn(async move {
            tokio::join!(
                updated(&target),
                refused(&target),
                broken(&target),
                interrupted(&target),
                new_keys(&target)
            )
        });
    }
    running.join_all().await;
}

async fn updated(target: &Target) {
    let name = &target.name;
    let site = Installed::new(target).await;
    let entry = fs::read(target.folder(&site.agent).join("agent.php")).unwrap();
    // Twice, because PHP remembers files that had the same names before.
    for version in ["1.0.1", "1.10.0"] {
        assert!(site.update(&release(version, |_| {})).await.unwrap());
        assert_eq!(site.version().await, version, "{name}");
        assert!(!site.has("previous") && !site.has("incoming"), "{name}");
        // The old version is out of reach.
        let old = site.ask(Some("previous"), "system.status", json!({})).await;
        assert_eq!(old.unwrap()["agent_version"], version, "{name}");
    }
    for older in ["1.10.0", "1.9.0"] {
        assert!(!site.update(&release(older, |_| {})).await.unwrap());
    }
    let now = fs::read(target.folder(&site.agent).join("agent.php")).unwrap();
    assert_eq!(entry, now, "{name}");
    let session = Reader::of(target, &site.agent, site.settings.clone())
        .open()
        .await;
    read_as::<PluginsList>(session.as_ref()).await.unwrap();
    site.remove().await;
}

/// The agent checks everything itself, whatever WPKeep sends.
async fn refused(target: &Target) {
    let name = &target.name;
    let site = Installed::new(target).await;
    let good = list_of(&code_with("1.1.0", &[&maker()]), EXPIRES).unwrap();
    let old = list_of(&code_with("1.0.0", &[&maker()]), EXPIRES).unwrap();
    let expired = list_of(&code_with("1.1.0", &[&maker()]), "2026-01-01").unwrap();
    let own = hash(&site.agent.bundle.files["agent.php"]);
    let entry = good.replace(&own, &"0".repeat(64));
    let raw = |text: &str, key: &SigningKey| {
        // The agent takes only the signature itself.
        let signature = read_signature(&sign(text, key)).unwrap();
        json!({"list": text, "signature": encode(&signature.to_bytes())})
    };
    let cases = [
        (raw(&good, &SigningKey::from_bytes(&[9; 32])), "signature"),
        (
            json!({"list": good, "signature": encode(&[0; 64])}),
            "signature",
        ),
        (json!({"list": good, "signature": ""}), "signature"),
        (
            json!({"list": good.replace("1.1.0", "1.2.0"), "signature": raw(&good, &maker())["signature"]}),
            "signature",
        ),
        (
            raw(&good.replace("wpkeep-agent", "other"), &maker()),
            "signature",
        ),
        (raw(&old, &maker()), "version"),
        (raw(&expired, &maker()), "too old"),
        (raw(&good.replace("\"7.4\"", "\"9.0\""), &maker()), "PHP"),
        (raw(&entry, &maker()), "main file"),
        (
            raw(&good.replace("src/Agent.php", "../Agent.php"), &maker()),
            "didn't accept",
        ),
        (
            raw(&good.replace("src/Agent.php", "src/sub/A.php"), &maker()),
            "didn't accept",
        ),
    ];
    for (input, word) in cases {
        let error = site.ask(None, "update.begin", input).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::UpdateFailed, "{name}: {error}");
        assert!(error.message.contains(word), "{name}, {word}: {error}");
    }
    assert!(!site.has("incoming"), "{name}");

    // A good list, and files that aren't the ones on it.
    site.ask(None, "update.begin", raw(&good, &spare()))
        .await
        .unwrap();
    for files in [
        json!({"Agent.php": "PD9waHA="}),
        json!({"../agent.php": "PD9waHA="}),
        json!({"Other.php": "PD9waHA="}),
        json!({"Agent.php": 1}),
    ] {
        let sent = site.ask(None, "update.files", json!({"files": files}));
        assert_eq!(sent.await.unwrap_err().code, ErrorCode::UpdateFailed);
    }
    let switched = site.ask(None, "update.switch", json!({})).await;
    assert_eq!(switched.unwrap_err().code, ErrorCode::UpdateFailed);
    assert_eq!(site.version().await, "1.0.0", "{name}");
    site.remove().await;
}

async fn broken(target: &Target) {
    let name = &target.name;
    let site = Installed::new(target).await;
    let cases = [
        // It never answers.
        ("1.1.0", "<?php if (;", "stays"),
        ("1.1.1", "<?php throw new \\Exception();", "stays"),
        // It answers while it is tried, and not once it is in use.
        (
            "1.1.2",
            "<?php if (basename(__DIR__) === 'src') { exit; }",
            "is back",
        ),
    ];
    for (version, start, word) in cases {
        let bad = release(version, |text| {
            *text = text.replacen("<?php", start, 1);
            // The namespace has to come first.
            if version != "1.1.0" {
                let line = "\nnamespace WPKeep\\Agent;\n";
                *text = text
                    .replacen(line, "", 1)
                    .replacen("<?php", &format!("<?php{line}"), 1);
            }
        });
        let error = site.update(&bad).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::UpdateFailed, "{name}: {error}");
        assert_eq!(error.effect, Effect::None, "{name}: {error}");
        assert!(error.message.contains(word), "{name}: {error}");
        assert_eq!(site.version().await, "1.0.0", "{name}");
        assert!(!site.has("previous") && !site.has("incoming"), "{name}");
    }
    // It can still take a good one.
    assert!(site.update(&release("1.2.0", |_| {})).await.unwrap());
    site.remove().await;
}

async fn interrupted(target: &Target) {
    let name = &target.name;
    let site = Installed::new(target).await;
    let folder = target.folder(&site.agent);
    // The server stopped between the two steps of the switch.
    fs::rename(folder.join("src"), folder.join("previous")).unwrap();
    assert_eq!(site.version().await, "1.0.0", "{name}");
    assert!(site.has("src") && !site.has("previous"), "{name}");

    // PHP may not write here.
    open_up(&folder, false);
    let error = site.update(&release("1.1.0", |_| {})).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::FilesystemError, "{name}");
    open_up(&folder, true);
    assert_eq!(site.version().await, "1.0.0", "{name}");

    // WPKeep went away in the middle, and comes back after an hour.
    fs::create_dir(folder.join("previous")).unwrap();
    open_up(&folder.join("previous"), true);
    fs::write(folder.join("previous/start.php"), "<?php exit;").unwrap();
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(4000);
    fs::File::open(folder.join("previous"))
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    let status = site.ask(Some("previous"), "system.status", json!({})).await;
    assert_eq!(status.unwrap()["agent_version"], "1.0.0", "{name}");
    assert!(!site.has("previous"), "{name}");
    site.remove().await;
}

async fn new_keys(target: &Target) {
    let name = &target.name;
    let mut site = Installed::new(target).await;
    let client = &target.client;
    let new = crate::new_key().unwrap();
    let signer = TestSigner(SigningKey::try_from(new.secret.expose()).unwrap());

    // Someone who doesn't have the new key can't offer it.
    let error = client
        .replace_key(
            &site.settings,
            &site.signer,
            &site.signer,
            &new.public,
            &context(),
        )
        .await;
    assert_eq!(error.unwrap_err().code, ErrorCode::InvalidInput, "{name}");
    let stranger = client
        .replace_key(&site.settings, &signer, &signer, &new.public, &context())
        .await;
    assert_eq!(stranger.unwrap_err().code, ErrorCode::RequestRejected);

    // Offered and not used yet, so the old one still works.
    let text = crate::signing::key_text(site.agent.bundle.agent_id, &encode(&new.public));
    let proof = ed25519_dalek::Signer::sign(&signer.0, text.as_bytes()).to_bytes();
    let offer = json!({"newKey": encode(&new.public), "proof": encode(&proof)});
    let offered = site.ask(None, "key.replace", offer).await.unwrap();
    assert_eq!(offered["offered"], true, "{name}");
    assert_eq!(site.version().await, "1.0.0", "{name}");

    client
        .replace_key(
            &site.settings,
            &site.signer,
            &signer,
            &new.public,
            &context(),
        )
        .await
        .unwrap();
    let old = site.ask(None, "system.status", json!({})).await;
    assert_eq!(old.unwrap_err().code, ErrorCode::RequestRejected, "{name}");
    site.signer = signer;
    assert_eq!(site.version().await, "1.0.0", "{name}");
    site.remove().await;
}
