#![allow(clippy::unwrap_used)]

mod support;

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use support::{Cut, Habit, Node, TestServer, context};
use wpkeep_core::contracts::{
    AdapterSession, AgentBundle, AgentId, AgentInstaller, Effect, ErrorCode, InstallMethod,
    InstallReceipt, Verification,
};

const SITE: &str = "/home/site/public_html";
const NAME: &str = "wpkeep-agent-0a1b2c3d4e5f6071";

fn bundle() -> AgentBundle {
    let files = [
        (".htaccess", b"RewriteEngine On".to_vec()),
        ("agent.php", b"<?php // agent".to_vec()),
        ("config.php", b"<?php // settings".to_vec()),
        ("src/Agent.php", vec![b'x'; 70_000]),
        ("src/start.php", b"<?php // start".to_vec()),
    ];
    AgentBundle {
        agent_id: AgentId::random(),
        folder: NAME.to_owned(),
        files: files.map(|(file, text)| (file.to_owned(), text)).into(),
    }
}

fn receipt(bundle: &AgentBundle) -> InstallReceipt {
    InstallReceipt {
        agent_id: bundle.agent_id,
        folder: bundle.folder.clone(),
    }
}

fn hashes(bundle: &AgentBundle) -> BTreeMap<String, String> {
    let hash = |content: &Vec<u8>| {
        let hash = Sha256::digest(content);
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    };
    let files = bundle.files.iter();
    files
        .map(|(name, text)| (name.clone(), hash(text)))
        .collect()
}

fn installer(session: &dyn AdapterSession) -> &dyn AgentInstaller {
    session.installer().unwrap()
}

/// What is left of the agent, without the part that all names share.
fn left(server: &TestServer) -> Vec<String> {
    let start = format!("{SITE}/{NAME}");
    let names = server.disk.lock().unwrap().names();
    names
        .iter()
        .filter_map(|name| name.strip_prefix(&start))
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn an_agent_comes_and_goes_without_a_command() {
    let server = TestServer::start(Habit::None).await;
    let before = server.disk.lock().unwrap().names();
    let session = server.client.open().await.unwrap();
    let installer = installer(session.as_ref());
    assert_eq!(installer.method(), InstallMethod::Sftp);

    let bundle = bundle();
    let receipt = installer.install(&bundle, &context()).await.unwrap();
    let rights = |file: &str| {
        let disk = server.disk.lock().unwrap();
        disk.about
            .get(format!("{SITE}/{NAME}{file}").as_bytes())
            .map(|about| about.2)
    };
    assert_eq!(rights("/agent.php"), Some(0o644));
    assert_eq!(rights("/config.php"), Some(0o644));

    // What the agent itself saves doesn't count.
    let log = format!("{SITE}/{NAME}/state/agent-log.php");
    server.put(&log, Node::File(b"notes".to_vec()));
    let found = installer.verify(&receipt, &context()).await.unwrap();
    assert_eq!(found, Verification::Hashes(hashes(&bundle)));
    server.put(
        format!("{SITE}/{NAME}/src/link.php"),
        Node::Link(b"start.php".to_vec()),
    );
    let found = installer.verify(&receipt, &context()).await.unwrap();
    assert_ne!(found, Verification::Hashes(hashes(&bundle)));

    installer.uninstall(&receipt, &context()).await.unwrap();
    assert_eq!(server.disk.lock().unwrap().names(), before);
    // Nothing is left to do.
    installer.uninstall(&receipt, &context()).await.unwrap();
    assert_eq!(server.disk.lock().unwrap().open, 0);
    assert_eq!(server.commands(), 0);
}

#[tokio::test]
async fn a_full_disk_leaves_nothing_behind() {
    let server = TestServer::start(Habit::None).await;
    server.disk.lock().unwrap().is_full = true;
    let session = server.client.open().await.unwrap();
    let agent = installer(session.as_ref());
    let error = agent.install(&bundle(), &context()).await.unwrap_err();
    assert_eq!(
        (error.code, error.effect),
        (ErrorCode::FilesystemError, Effect::None)
    );
    assert_eq!(left(&server), [""; 0]);
}

/// The connection can end at any moment. An agent without all of its files
/// must never have its settings, because then it would start.
#[tokio::test]
async fn a_lost_connection_never_leaves_an_agent_that_works() {
    let bundle = bundle();
    for removing in [false, true] {
        let mut at = 0;
        loop {
            let mut is_done = false;
            for cut in [Cut::Before(at), Cut::After(at)] {
                let server = TestServer::start(Habit::None).await;
                let session = server.client.open().await.unwrap();
                let agent = installer(session.as_ref());
                if removing {
                    agent.install(&bundle, &context()).await.unwrap();
                }
                server.disk.lock().unwrap().cut = Some(cut);
                let result = if removing {
                    agent.uninstall(&receipt(&bundle), &context()).await
                } else {
                    agent.install(&bundle, &context()).await.map(|_| ())
                };
                server.disk.lock().unwrap().cut = None;
                let rest = left(&server);
                let has = |file: &str| rest.iter().any(|name| name == file);
                // Each file, the two folders, and nothing else.
                let is_whole = rest.len() == bundle.files.len() + 2;
                match &result {
                    Ok(()) => {
                        is_done = true;
                        assert_eq!(rest.is_empty(), removing, "{cut:?}: {rest:?}");
                    }
                    Err(error) => {
                        let codes = [ErrorCode::ConnectionLost, ErrorCode::PartialFailure];
                        assert!(codes.contains(&error.code), "{cut:?}: {error}");
                        if !rest.is_empty() && !is_whole {
                            assert_ne!(error.effect, Effect::None, "{cut:?}: {rest:?}");
                        }
                    }
                }
                assert!(!has("/config.php") || is_whole, "{cut:?}: {rest:?}");

                // The next try ends it in any case.
                let session = server.client.open().await.unwrap();
                let agent = installer(session.as_ref());
                let again = agent.uninstall(&receipt(&bundle), &context()).await;
                again.unwrap();
                assert!(left(&server).is_empty(), "{cut:?}");
            }
            if is_done {
                assert!(at > 10, "nothing was cut");
                break;
            }
            at += 1;
        }
    }
}

#[tokio::test]
async fn nothing_but_an_agents_folder_is_ever_touched() {
    let server = TestServer::start(Habit::None).await;
    let session = server.client.open().await.unwrap();
    let agent = installer(session.as_ref());
    let bundle = bundle();

    for name in ["wp-content", "", "..", "wpkeep-agent-abcdefgh/.."] {
        let mut other = bundle.clone();
        other.folder = name.to_owned();
        let error = agent.install(&other, &context()).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput, "{name:?}");
        let error = agent.uninstall(&receipt(&other), &context()).await;
        assert_eq!(error.unwrap_err().code, ErrorCode::InvalidInput, "{name:?}");
    }
    let mut other = bundle.clone();
    other.files.insert("../index.php".to_owned(), Vec::new());
    let error = agent.install(&other, &context()).await.unwrap_err();
    assert_eq!(
        (error.code, error.effect),
        (ErrorCode::InvalidInput, Effect::None)
    );

    // Something is there already, and stays as it is.
    server.put("/home/site/other/keep.txt", Node::File(b"keep".to_vec()));
    let link = Node::Link(b"/home/site/other".to_vec());
    server.put(format!("{SITE}/{NAME}"), link);
    let before = server.disk.lock().unwrap().names();
    let error = agent.install(&bundle, &context()).await.unwrap_err();
    assert_eq!(error.effect, Effect::None);
    let error = agent.uninstall(&receipt(&bundle), &context()).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::FilesystemError);
    assert_eq!(server.disk.lock().unwrap().names(), before);
}

#[tokio::test]
async fn root_only_looks() {
    let mut server = TestServer::start(Habit::None).await;
    server.client.set("user", "root");
    let before = server.disk.lock().unwrap().names();
    let session = server.client.open().await.unwrap();
    let agent = installer(session.as_ref());
    let error = agent.install(&bundle(), &context()).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
    let error = agent.uninstall(&receipt(&bundle()), &context()).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::PermissionDenied);
    assert_eq!(server.disk.lock().unwrap().names(), before);
}
