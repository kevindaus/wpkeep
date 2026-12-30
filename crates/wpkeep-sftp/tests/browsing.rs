#![allow(clippy::unwrap_used)]

mod support;

use std::{sync::Arc, time::Duration};

use serde_json::json;
use support::{Habit, Node, TestServer, context, password};
use wpkeep_core::{
    contracts::{AdapterSession, ErrorCode, IdentityStrength, Operation, Result},
    operations::{
        FileEntry, FileKind, FilesInfo, FilesInfoOutput, FilesList, FilesListOutput, LinkLeads,
        MOST_ENTRIES, SystemInfo,
    },
};
use wpkeep_sftp::find_sites;
use wpkeep_testkit::{AdapterUnderTest, broken_adapter_rules};

const SITE: &str = "/home/site/public_html";

async fn list(session: &dyn AdapterSession, path: &str) -> Result<FilesListOutput> {
    let input = json!({ "path": path });
    let value = session.run(&FilesList::ID, input, &context()).await?;
    Ok(serde_json::from_value(value).unwrap())
}

async fn info(session: &dyn AdapterSession, path: &str) -> Result<Option<FileEntry>> {
    let input = json!({ "path": path });
    let value = session.run(&FilesInfo::ID, input, &context()).await?;
    let output: FilesInfoOutput = serde_json::from_value(value).unwrap();
    Ok(output.entry)
}

fn link(to: &str) -> Node {
    Node::Link(to.into())
}

#[tokio::test]
async fn every_adapter_rule_is_followed() {
    let mut server = TestServer::start(Habit::None).await;
    let right = server.client.profile.clone();
    server.client.use_password("wpkeep-fake-secret-wrong");
    let test = AdapterUnderTest {
        adapter: Arc::new(server.client.adapter()),
        profile: right,
        authentication: server.client.logins.clone(),
        wrong_credential: server.client.profile.credential.unwrap(),
        read: FilesList::ID,
        input: json!({ "path": "" }),
    };
    assert_eq!(broken_adapter_rules(&test).await, Vec::<String>::new());
    assert_eq!(server.commands(), 0);
}

#[tokio::test]
async fn an_account_that_only_transfers_files_shows_its_site() {
    let server = TestServer::start(Habit::None).await;
    let session = server.client.open().await.unwrap();
    let identity = session.identify(&context()).await.unwrap();
    assert_eq!(identity.strength, IdentityStrength::PathOnly);
    assert_eq!(identity.database_hash.unwrap().len(), 64);

    let top = list(session.as_ref(), "").await.unwrap();
    let names: Vec<_> = top
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["wp-config.php", "wp-content", "wp-includes", "wp-load.php"]
    );
    assert!(!top.has_more);
    assert_eq!(top.entries[0].kind, FileKind::File);
    assert_eq!(top.entries[0].rights, Some(0o640));
    assert_eq!(top.entries[0].modified, Some(1_700_000_000));
    assert_eq!(top.entries[1].kind, FileKind::Folder);

    let below = list(session.as_ref(), "wp-content").await.unwrap();
    assert_eq!(below.entries[0].name, "uploads");
    let file = info(session.as_ref(), "wp-includes/version.php").await;
    assert_eq!(file.unwrap().unwrap().name, "version.php");
    assert_eq!(info(session.as_ref(), "missing").await.unwrap(), None);
    assert_eq!(info(session.as_ref(), "missing/too").await.unwrap(), None);
    assert_eq!(
        info(session.as_ref(), "").await.unwrap().unwrap().kind,
        FileKind::Folder
    );

    let missing = list(session.as_ref(), "missing").await.unwrap_err();
    assert_eq!(missing.code, ErrorCode::FilesystemError);
    let other = session.run(&SystemInfo::ID, json!({}), &context()).await;
    assert_eq!(other.unwrap_err().code, ErrorCode::Unsupported);

    // Everything that was opened is closed again.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(server.disk.lock().unwrap().open, 0);
    assert_eq!(server.commands(), 0);
}

#[tokio::test]
async fn nothing_outside_the_site_can_be_reached() {
    for habit in [Habit::None, Habit::KeepsLinks] {
        let server = TestServer::start(habit).await;
        server.put("/etc/passwd", Node::File(b"root".to_vec()));
        server.put(
            "/home/site/public_html_old/secret",
            Node::File(b"x".to_vec()),
        );
        server.put(format!("{SITE}/up"), link("../.."));
        server.put(format!("{SITE}/etc"), link("/etc"));
        server.put(format!("{SITE}/passwd"), link("/etc/passwd"));
        // Begins with the same letters as the site's folder.
        server.put(format!("{SITE}/old"), link("/home/site/public_html_old"));
        server.put(format!("{SITE}/hop"), link("etc"));
        let session = server.client.open().await.unwrap();

        for path in [
            "up",
            "up/site",
            "etc",
            "etc/passwd",
            "old/secret",
            "old",
            "hop",
        ] {
            let error = list(session.as_ref(), path).await.unwrap_err();
            assert_eq!(error.code, ErrorCode::PathOutsideRoot, "{path}");
        }
        for path in ["etc/passwd", "up/site", "hop/passwd", "old/secret"] {
            let error = info(session.as_ref(), path).await.unwrap_err();
            assert_eq!(error.code, ErrorCode::PathOutsideRoot, "{path}");
        }
        for path in ["..", "../x", "/etc", "a/../../x", "a//b", "a\0b"] {
            let error = list(session.as_ref(), path).await.unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidInput, "{path}");
        }

        let top = list(session.as_ref(), "").await.unwrap();
        for name in ["up", "etc", "passwd", "old", "hop"] {
            let entry = top.entries.iter().find(|entry| entry.name == name).unwrap();
            assert_eq!(entry.kind, FileKind::Link);
            assert_eq!(
                entry.link.as_ref().unwrap().leads,
                LinkLeads::Outside,
                "{name}"
            );
        }
        let shown = info(session.as_ref(), "passwd").await.unwrap().unwrap();
        assert_eq!(shown.link.unwrap().target, "/etc/passwd");
    }
}

#[tokio::test]
async fn links_inside_the_site_work() {
    let server = TestServer::start(Habit::None).await;
    server.put(
        format!("{SITE}/wp-content/uploads/a.jpg"),
        Node::File(vec![1]),
    );
    server.put(format!("{SITE}/media"), link("wp-content/uploads"));
    server.put(format!("{SITE}/photo"), link("media/a.jpg"));
    server.put(format!("{SITE}/gone"), link("nowhere"));
    server.put(format!("{SITE}/circle"), link("circle"));
    let session = server.client.open().await.unwrap();

    let below = list(session.as_ref(), "media").await.unwrap();
    assert_eq!(below.entries[0].name, "a.jpg");
    let top = list(session.as_ref(), "").await.unwrap();
    for (name, leads) in [
        ("media", LinkLeads::ToFolder),
        ("photo", LinkLeads::ToFile),
        ("gone", LinkLeads::Nowhere),
        ("circle", LinkLeads::Nowhere),
    ] {
        let entry = top.entries.iter().find(|entry| entry.name == name).unwrap();
        assert_eq!(entry.link.as_ref().unwrap().leads, leads, "{name}");
    }
}

#[tokio::test]
async fn a_site_folder_can_be_a_link_or_the_top() {
    let mut server = TestServer::start(Habit::None).await;
    server.put("/home/site/www", link("public_html"));
    server.client.set("path", "/home/site/www");
    let session = server.client.open().await.unwrap();
    assert!(list(session.as_ref(), "wp-content").await.is_ok());

    server.disk.lock().unwrap().site("", "top");
    server.client.set("path", "/");
    let session = server.client.open().await.unwrap();
    session.identify(&context()).await.unwrap();
    let below = list(session.as_ref(), "wp-content").await.unwrap();
    assert_eq!(below.entries[0].name, "uploads");
}

#[tokio::test]
async fn odd_names_and_huge_folders_are_shown_honestly() {
    let server = TestServer::start(Habit::None).await;
    server.put(
        [SITE.as_bytes(), b"/odd/caf\xe9"].concat(),
        Node::File(vec![]),
    );
    server.put(format!("{SITE}/odd/日本 \"é\"\n.txt"), Node::File(vec![]));
    server.put(format!("{SITE}/odd/pipe"), Node::Pipe);
    for number in 0..=MOST_ENTRIES {
        server.put(format!("{SITE}/many/{number}"), Node::Folder);
    }
    for number in 0..600 {
        server.put(format!("{SITE}/links/{number}"), link("nowhere"));
    }
    let session = server.client.open().await.unwrap();

    let odd = list(session.as_ref(), "odd").await.unwrap().entries;
    let shown: Vec<_> = odd
        .iter()
        .map(|entry| (entry.name.as_str(), entry.is_exact_name, entry.kind))
        .collect();
    assert_eq!(
        shown,
        [
            ("caf\u{fffd}", false, FileKind::File),
            ("pipe", true, FileKind::Other),
            ("日本 \"é\"\n.txt", true, FileKind::File),
        ]
    );
    let many = list(session.as_ref(), "many").await.unwrap();
    assert_eq!((many.entries.len(), many.has_more), (MOST_ENTRIES, true));
    let links = list(session.as_ref(), "links").await.unwrap().entries;
    let unchecked = links
        .iter()
        .filter(|entry| entry.link.as_ref().unwrap().leads == LinkLeads::Unchecked);
    assert_eq!(unchecked.count(), 100);
}

#[tokio::test]
async fn a_folder_without_wordpress_is_refused() {
    let mut server = TestServer::start(Habit::None).await;
    server.put("/home/site/empty", Node::Folder);
    server.client.set("path", "/home/site/empty");
    let session = server.client.open().await.unwrap();
    let error = session.identify(&context()).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidInput);

    for path in ["/home/site/missing", "/home/site/public_html/wp-load.php"] {
        server.client.set("path", path);
        let error = server.client.open().await.err().unwrap();
        assert_eq!(error.code, ErrorCode::InvalidInput, "{path}");
    }
}

#[tokio::test]
async fn settings_that_may_not_be_read_do_not_stop_the_connection() {
    let server = TestServer::start(Habit::None).await;
    let config = format!("{SITE}/wp-config.php");
    server.disk.lock().unwrap().closed.push(config.into());
    let session = server.client.open().await.unwrap();
    let identity = session.identify(&context()).await.unwrap();
    assert_eq!(identity.database_hash, None);

    server
        .disk
        .lock()
        .unwrap()
        .closed
        .push(format!("{SITE}/wp-content").into());
    let error = list(session.as_ref(), "wp-content").await.unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);
}

#[tokio::test]
async fn servers_without_working_sftp_are_explained() {
    for habit in [Habit::NoSftp, Habit::Greets] {
        let server = TestServer::start(habit).await;
        let error = server.client.open().await.err().unwrap();
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert!(!error.message.contains("Welcome"));
    }
    let server = TestServer::start(Habit::HangsUp).await;
    let session = server.client.open().await.unwrap();
    let error = list(session.as_ref(), "").await.unwrap_err();
    assert_eq!(error.code, ErrorCode::ConnectionLost);
}

#[tokio::test]
async fn sites_are_found_where_hosts_put_them() {
    let mut server = TestServer::start(Habit::None).await;
    {
        let mut disk = server.disk.lock().unwrap();
        disk.site("/home/site/applications/one/public_html", "one");
        disk.site("/home/site/public_html/blog", "blog");
        disk.site("/home/site/.trash/old", "old");
        disk.site("/srv/other", "other");
        disk.put("/home/site/www", link("public_html"));
        disk.put("/home/site/elsewhere", link("/srv"));
        disk.put("/home/site/private", Node::Folder);
        disk.closed.push(b"/home/site/private".to_vec());
    }
    server.client.set("path", "");
    let error = server.client.open().await.err().unwrap();
    assert_eq!(error.code, ErrorCode::InvalidInput);

    let client = &server.client;
    let found = find_sites(
        &client.profile,
        client.logins.as_ref(),
        &client.host_keys,
        &context(),
    )
    .await
    .unwrap();
    let folders: Vec<_> = found.iter().map(|site| site.folder.as_str()).collect();
    assert_eq!(
        folders,
        [
            "/home/site/public_html",
            "/home/site/public_html/blog",
            "/home/site/applications/one/public_html",
        ]
    );
    assert_eq!(found[0].wordpress_version.as_deref(), Some("7.0"));
    assert!(!format!("{found:?}").contains(&password()));
}
