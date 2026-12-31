//! Tests against OpenSSH and ProFTPD in a container. Both refuse every
//! command. They only run through `tests/server/run.sh`.
#![allow(clippy::unwrap_used)]

mod support;

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use serde_json::json;
use support::{Client, context, password};
use wpkeep_core::{
    contracts::{
        AdapterSession, AgentBundle, AgentId, ErrorCode, FileSink, FileSource, IdentityStrength,
        OldKind, Operation, OperationId, Result, RunContext, Verification,
    },
    operations::{
        FileKind, FileSaved, FileText, FilesDelete, FilesDeleteOutput, FilesDownload,
        FilesDownloadOutput, FilesInfo, FilesInfoOutput, FilesList, FilesListOutput,
        FilesMakeFolder, FilesMove, FilesPutBack, FilesRead, FilesReadPrivate, FilesUpload,
        FilesWrite, LinkLeads,
    },
};
use wpkeep_sftp::find_sites;
use wpkeep_testkit::{AdapterUnderTest, FakeHistory, broken_adapter_rules};

const SITE: &str = "/www/public_html";

async fn client() -> Client {
    let address: SocketAddr = std::env::var("WPKEEP_TEST_SFTP").unwrap().parse().unwrap();
    let mut client = Client::new(&address.ip().to_string(), address.port(), "site", SITE);
    client.use_password(&password());
    client.accept_server().await;
    client
}

async fn list(session: &dyn AdapterSession, path: &str) -> Result<FilesListOutput> {
    let input = json!({ "path": path });
    let value = session.run(&FilesList::ID, input, &context()).await?;
    Ok(serde_json::from_value(value).unwrap())
}

#[tokio::test]
#[ignore = "needs the test servers"]
async fn every_adapter_rule_is_followed() {
    let mut client = client().await;
    let right = client.profile.clone();
    client.use_password("wpkeep-fake-secret-wrong");
    let test = AdapterUnderTest {
        adapter: Arc::new(client.adapter()),
        profile: right,
        authentication: client.logins.clone(),
        wrong_credential: client.profile.credential.unwrap(),
        read: FilesList::ID,
        input: json!({ "path": "wp-content" }),
    };
    assert_eq!(broken_adapter_rules(&test).await, Vec::<String>::new());
}

#[tokio::test]
#[ignore = "needs the test servers"]
async fn a_site_is_found_and_shown() {
    let mut client = client().await;
    client.set("path", "");
    let found = find_sites(
        &client.profile,
        client.logins.as_ref(),
        &client.host_keys,
        &context(),
    )
    .await
    .unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].folder, SITE);
    assert_eq!(found[0].wordpress_version.as_deref(), Some("7.0"));

    client.set("path", SITE);
    let session = client.open().await.unwrap();
    let identity = session.identify(&context()).await.unwrap();
    assert_eq!(identity.strength, IdentityStrength::PathOnly);
    assert!(identity.database_hash.is_some());

    let top = list(session.as_ref(), "").await.unwrap().entries;
    let entry = |name: &str| top.iter().find(|entry| entry.name == name).unwrap();
    assert_eq!(entry("wp-config.php").rights, Some(0o640));
    assert_eq!(entry("wp-config.php").kind, FileKind::File);
    assert_eq!(entry("wp-content").kind, FileKind::Folder);
    let leads = |name| entry(name).link.as_ref().unwrap().leads;
    assert_eq!(leads("media"), LinkLeads::ToFolder);
    assert_eq!(leads("gone"), LinkLeads::Nowhere);
    assert_eq!(leads("out"), LinkLeads::Outside);
    assert_eq!(leads("secret"), LinkLeads::Outside);

    let mut names: Vec<_> = list(session.as_ref(), "media")
        .await
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| (entry.name, entry.is_exact_name))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            ("caf\u{fffd}.txt".to_owned(), false),
            ("it's \"é\" 日本.txt".to_owned(), true),
            ("video.mp4".to_owned(), true),
        ]
    );
    let cache = list(session.as_ref(), "wp-content/cache").await.unwrap();
    assert_eq!((cache.entries.len(), cache.has_more), (3000, false));
}

#[tokio::test]
#[ignore = "needs the test servers"]
async fn nothing_outside_the_site_can_be_reached() {
    let session = client().await.open().await.unwrap();
    for path in ["out", "out/secret.txt", "secret"] {
        let error = list(session.as_ref(), path).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::PathOutsideRoot, "{path}");
    }
    let input = json!({ "path": "out/secret.txt" });
    let error = session.run(&FilesInfo::ID, input, &context()).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::PathOutsideRoot);

    let error = list(session.as_ref(), "wp-content/private").await;
    assert_eq!(error.unwrap_err().code, ErrorCode::PermissionDenied);
    let input = json!({ "path": "wp-content/missing.txt" });
    let missing = session.run(&FilesInfo::ID, input, &context()).await;
    let missing: FilesInfoOutput = serde_json::from_value(missing.unwrap()).unwrap();
    assert_eq!(missing.entry, None);
}

/// Counts what arrives.
#[derive(Default)]
struct Sink(AtomicU64);

#[async_trait]
impl FileSink for Sink {
    async fn expect(&self, _: u64) -> Result<()> {
        Ok(())
    }

    async fn write(&self, data: Vec<u8>) -> Result<()> {
        self.0.fetch_add(data.len() as u64, Ordering::Relaxed);
        Ok(())
    }
}

#[tokio::test]
#[ignore = "needs the test servers"]
async fn files_are_read_and_downloaded() {
    let session = client().await.open().await.unwrap();
    let read = async |how: OperationId, path: &str| -> Result<FileText> {
        let value = session
            .run(&how, json!({ "path": path }), &context())
            .await?;
        Ok(serde_json::from_value(value).unwrap())
    };
    let config = read(FilesRead::ID, "wp-config.php").await.unwrap_err();
    assert_eq!(config.code, ErrorCode::ConfirmationRequired);
    let config = read(FilesReadPrivate::ID, "wp-config.php").await.unwrap();
    assert!(config.text.unwrap().contains(&password()));
    let secret = read(FilesReadPrivate::ID, "secret").await.unwrap_err();
    assert_eq!(secret.code, ErrorCode::PathOutsideRoot);

    let sink = Arc::new(Sink::default());
    let mut context = context();
    context.download = Some(sink.clone());
    let input = json!({ "path": "media/video.mp4" });
    let done = session.run(&FilesDownload::ID, input, &context).await;
    let done: FilesDownloadOutput = serde_json::from_value(done.unwrap()).unwrap();
    assert_eq!(
        (done.bytes, sink.0.load(Ordering::Relaxed)),
        (100_000_000, 100_000_000)
    );
    let hash = read(FilesRead::ID, "wp-content/video.hash").await.unwrap();
    assert_eq!(hash.text.unwrap(), done.hash);
}

/// Gives this many bytes.
struct Zeros(u64, AtomicU64);

#[async_trait]
impl FileSource for Zeros {
    fn size(&self) -> u64 {
        self.0
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        let sent = self.1.fetch_add(100_000, Ordering::Relaxed);
        let now = usize::try_from(self.0.saturating_sub(sent).min(100_000)).unwrap();
        Ok((now > 0).then(|| vec![0; now]))
    }
}

#[tokio::test]
#[ignore = "needs the test servers"]
async fn files_are_changed() {
    let client = client().await;
    let session = client.open().await.unwrap();
    let history = FakeHistory::default();
    let changing = || -> RunContext {
        let mut context = context();
        context.history = Some(Arc::new(history.clone()));
        context
    };
    let run = async |operation: OperationId, input| {
        let context = changing();
        session.run(&operation, input, &context).await
    };
    let rights = async |path: &str| {
        let info = run(FilesInfo::ID, json!({ "path": path })).await.unwrap();
        let info: FilesInfoOutput = serde_json::from_value(info).unwrap();
        info.entry.and_then(|entry| entry.rights)
    };
    let text = async |path: &str| -> FileText {
        let text = run(FilesRead::ID, json!({ "path": path })).await.unwrap();
        serde_json::from_value(text).unwrap()
    };

    // The group that the web server reads through stays. The group itself is
    // checked by WPKeep, because it is refused otherwise.
    for new in ["<?php // new\n", "<?php // old\n"] {
        let opened = text("index.php").await;
        let input = json!({ "path": "index.php", "text": new, "opened": opened.hash });
        let saved = run(FilesWrite::ID, input.clone()).await.unwrap();
        let saved: FileSaved = serde_json::from_value(saved).unwrap();
        let old = history.copy(saved.old.unwrap()).unwrap();
        assert_eq!(old.entries[0].1, opened.text.unwrap().into_bytes());
        assert_eq!(text("index.php").await.text.unwrap(), new);
        assert_eq!(rights("index.php").await, Some(0o640));
        let again = run(FilesWrite::ID, input).await.unwrap_err();
        assert_eq!(again.code, ErrorCode::FileChanged);
    }
    let foreign = text("foreign.php").await.hash;
    let input = json!({ "path": "foreign.php", "text": "x", "opened": foreign });
    let refused = run(FilesWrite::ID, input).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::PermissionDenied);

    let folder = json!({ "path": "wp-content/new ü" });
    run(FilesMakeFolder::ID, folder.clone()).await.unwrap();
    let again = run(FilesMakeFolder::ID, folder).await.unwrap_err();
    assert_eq!(again.code, ErrorCode::FileChanged);
    let mut context = changing();
    context.upload = Some(Arc::new(Zeros(20_000_001, AtomicU64::new(0))));
    let input =
        json!({ "path": "wp-content/new ü/a.zip", "replace": false, "without_copy": false });
    session
        .run(&FilesUpload::ID, input, &context)
        .await
        .unwrap();
    // As its folder has them, which each server decides.
    let folder = rights("wp-content/new ü").await.unwrap();
    let file = rights("wp-content/new ü/a.zip").await.unwrap();
    assert_eq!(file, folder & 0o664);

    let moved = |from: &str, to: &str| run(FilesMove::ID, json!({ "from": from, "to": to }));
    moved("wp-content/new ü", "wp-content/moved").await.unwrap();
    // The other server has used the first one.
    let link = "wp-content/moved/link";
    if moved("wp-content/spare1", link).await.is_err() {
        moved("wp-content/spare2", link).await.unwrap();
    }
    let taken = moved("wp-content/moved/a.zip", "index.php").await;
    assert_eq!(taken.unwrap_err().code, ErrorCode::FileChanged);

    let input = json!({ "path": "wp-content/moved", "without_copy": false });
    let done = run(FilesDelete::ID, input).await.unwrap();
    let done: FilesDeleteOutput = serde_json::from_value(done).unwrap();
    let old = history.copy(done.old.unwrap()).unwrap();
    let sizes: Vec<_> = old
        .entries
        .iter()
        .map(|(entry, content)| (entry.kind.clone(), content.len()))
        .collect();
    assert_eq!(sizes.len(), 3);
    assert!(sizes.contains(&(OldKind::File, 20_000_001)));
    // ProFTPD gives the complete path instead of what the link says.
    let is_link =
        |kind: &OldKind| matches!(kind, OldKind::Link { target } if target.ends_with(b"nowhere"));
    assert!(sizes.iter().any(|(kind, _)| is_link(kind)));
    assert_eq!(rights("wp-content/moved").await, None);

    let input = json!({
        "old": done.old,
        "path": "wp-content/moved",
        "replace": false,
        "without_copy": false,
    });
    run(FilesPutBack::ID, input).await.unwrap();
    assert_eq!(rights("wp-content/moved").await, Some(folder));
    assert_eq!(rights("wp-content/moved/a.zip").await, Some(file));
    let back = list(session.as_ref(), "wp-content/moved").await.unwrap();
    let size = |name: &str| {
        let entry = back.entries.iter().find(|entry| entry.name == name);
        entry.unwrap().size.unwrap()
    };
    assert_eq!(size("a.zip"), 20_000_001);
    let link = back.entries.iter().find_map(|entry| entry.link.clone());
    assert!(link.unwrap().target.ends_with("nowhere"));
    let input = json!({ "path": "wp-content/moved", "without_copy": true });
    run(FilesDelete::ID, input).await.unwrap();
    assert_eq!(history.left(), []);
    let top = list(session.as_ref(), "").await.unwrap().entries;
    assert!(!top.iter().any(|entry| entry.name.starts_with(".wpkeep-")));
}

#[tokio::test]
#[ignore = "needs the test servers"]
async fn an_agent_comes_and_goes() {
    let session = client().await.open().await.unwrap();
    let installer = session.installer().unwrap();
    // Both servers have the same files.
    let folder = format!("wpkeep-agent-{}", uuid::Uuid::new_v4().simple());
    let files = [
        ("agent.php", 10),
        ("config.php", 20),
        ("src/Agent.php", 100_000),
    ];
    let bundle = AgentBundle {
        agent_id: AgentId::random(),
        folder: folder.clone(),
        files: files
            .map(|(name, size)| (name.to_owned(), vec![b'x'; size]))
            .into(),
    };
    let receipt = installer.install(&bundle, &context()).await.unwrap();
    let Verification::Hashes(found) = installer.verify(&receipt, &context()).await.unwrap() else {
        panic!("SFTP can look at the files");
    };
    let names: Vec<_> = found.keys().map(String::as_str).collect();
    assert_eq!(names, files.map(|(name, _)| name));
    for entry in list(session.as_ref(), &folder).await.unwrap().entries {
        let wanted = if entry.name == "src" { 0o755 } else { 0o644 };
        assert_eq!(entry.rights.unwrap() & 0o777, wanted, "{}", entry.name);
    }
    installer.uninstall(&receipt, &context()).await.unwrap();
    let top = list(session.as_ref(), "").await.unwrap().entries;
    assert!(!top.iter().any(|entry| entry.name == folder));
}
