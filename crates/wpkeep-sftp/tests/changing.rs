#![allow(clippy::unwrap_used)]

mod support;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::{ACCOUNT, Cut, Habit, Node, TestServer, context};
use wpkeep_core::{
    contracts::{
        AdapterSession, CapabilityState, Effect, ErrorCode, FileChange, FileSource, OldFilesId,
        OldKind, Operation, OperationId, Result, RunContext,
    },
    operations::{
        FileSaved, FilesDelete, FilesDeleteOutput, FilesList, FilesMakeFolder, FilesMove,
        FilesPutBack, FilesUpload, FilesWrite, LARGEST_COPY,
    },
};
use wpkeep_testkit::FakeHistory;

const SITE: &str = "/home/site/public_html";
const PAGE: &str = "/home/site/public_html/index.php";
const OLD: &str = "<?php // old";
const NEW: &str = "<?php // new";

fn hash(text: impl AsRef<[u8]>) -> String {
    let hash = Sha256::digest(text);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A file on this computer, in pieces that fit no server.
struct Source {
    pieces: Mutex<Vec<Vec<u8>>>,
    size: u64,
    /// Imitates a user who stops after the first piece.
    stop: Option<RunContext>,
}

impl Source {
    fn new(bytes: &[u8]) -> Self {
        let mut pieces: Vec<_> = bytes.chunks(100_000).map(<[u8]>::to_vec).collect();
        pieces.reverse();
        Self {
            pieces: Mutex::new(pieces),
            size: bytes.len() as u64,
            stop: None,
        }
    }
}

#[async_trait]
impl FileSource for Source {
    fn size(&self) -> u64 {
        self.size
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        let piece = self.pieces.lock().unwrap().pop();
        if let Some(context) = &self.stop {
            context.cancel.cancel();
        }
        Ok(piece)
    }
}

struct Site {
    server: TestServer,
    session: Box<dyn AdapterSession>,
    history: FakeHistory,
}

impl Site {
    async fn start(habit: Habit) -> Self {
        let server = TestServer::start(habit).await;
        server.put(PAGE, Node::File(OLD.into()));
        Self {
            session: server.client.open().await.unwrap(),
            server,
            history: FakeHistory::default(),
        }
    }

    async fn run(&self, operation: OperationId, input: Value) -> Result<Value> {
        let mut context = context();
        context.history = Some(Arc::new(self.history.clone()));
        self.session.run(&operation, input, &context).await
    }

    async fn write(&self, path: &str, text: &str, opened: Option<&str>) -> Result<FileSaved> {
        let opened = opened.map(hash);
        let input = json!({ "path": path, "text": text, "opened": opened });
        let saved = self.run(FilesWrite::ID, input).await?;
        Ok(serde_json::from_value(saved).unwrap())
    }

    async fn upload(&self, path: &str, source: Source, how: (bool, bool)) -> Result<FileSaved> {
        let mut context = source.stop.clone().unwrap_or_else(context);
        context.history = Some(Arc::new(self.history.clone()));
        context.upload = Some(Arc::new(source));
        let (replace, without_copy) = how;
        let input = json!({ "path": path, "replace": replace, "without_copy": without_copy });
        let saved = self.session.run(&FilesUpload::ID, input, &context).await?;
        Ok(serde_json::from_value(saved).unwrap())
    }

    async fn delete(&self, path: &str, without_copy: bool) -> Result<FilesDeleteOutput> {
        let input = json!({ "path": path, "without_copy": without_copy });
        let done = self.run(FilesDelete::ID, input).await?;
        Ok(serde_json::from_value(done).unwrap())
    }

    async fn make_folder(&self, path: &str) -> Result<Value> {
        self.run(FilesMakeFolder::ID, json!({ "path": path })).await
    }

    async fn move_to(&self, from: &str, to: &str) -> Result<Value> {
        let input = json!({ "from": from, "to": to });
        self.run(FilesMove::ID, input).await
    }

    async fn put_back(&self, old: OldFilesId, path: &str, replace: bool) -> Result<Value> {
        let input = json!({ "old": old, "path": path, "replace": replace, "without_copy": false });
        self.run(FilesPutBack::ID, input).await
    }

    fn rights(&self, path: &str) -> u32 {
        let disk = self.server.disk.lock().unwrap();
        disk.about[path.as_bytes()].2
    }

    fn content(&self, path: &str) -> Option<Vec<u8>> {
        self.server.disk.lock().unwrap().content(path)
    }

    fn is_there(&self, path: &str) -> bool {
        let disk = self.server.disk.lock().unwrap();
        disk.nodes.contains_key(path.as_bytes())
    }

    /// Nothing temporary is on the server, in the notes or in the history.
    fn assert_tidy(&self, copies: usize) {
        let names = self.server.disk.lock().unwrap().names();
        assert!(!names.iter().any(|name| name.contains(".wpkeep-")));
        assert_eq!(self.history.left(), []);
        assert_eq!(self.history.copies().len(), copies);
    }
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> ErrorCode {
    let error = result.unwrap_err();
    assert_eq!(error.effect, Effect::None, "{error:?}");
    error.code
}

#[tokio::test]
async fn a_text_is_replaced_and_its_old_version_kept() {
    for habit in [Habit::None, Habit::NoSwitch] {
        let site = Site::start(habit).await;
        let place = PAGE.as_bytes().to_vec();
        let about = (ACCOUNT, ACCOUNT, 0o604);
        let disk = &site.server.disk;
        disk.lock().unwrap().about.insert(place.clone(), about);

        let saved = site.write("index.php", NEW, Some(OLD)).await.unwrap();
        assert_eq!(saved.hash, hash(NEW));
        assert_eq!(site.content(PAGE).unwrap(), NEW.as_bytes());
        assert_eq!(disk.lock().unwrap().about[&place], about);
        let old = site.history.copy(saved.old.unwrap()).unwrap();
        assert_eq!(old.about.path, "index.php");
        assert_eq!(old.about.change, FileChange::Replaced);
        assert_eq!(old.entries[0].0.rights, Some(0o604));
        assert_eq!(old.entries[0].1, OLD.as_bytes());
        site.assert_tidy(1);

        let new = site.write("wp-content/new.txt", "", None).await.unwrap();
        assert_eq!(new.old, None);
        let place = format!("{SITE}/wp-content/new.txt");
        assert_eq!(site.content(&place).unwrap(), b"");
        // As its folder suggests, so that the web server can read it.
        let rights = disk.lock().unwrap().about[place.as_bytes()].2;
        assert_eq!(rights, 0o644);
        site.assert_tidy(1);
    }
}

#[tokio::test]
async fn newer_work_is_never_overwritten() {
    let site = Site::start(Habit::None).await;
    let changed = ErrorCode::FileChanged;
    assert_eq!(
        code(site.write("index.php", NEW, Some("opened long ago")).await),
        changed
    );
    assert_eq!(code(site.write("index.php", NEW, None).await), changed);
    assert_eq!(code(site.write("gone.php", NEW, Some(OLD)).await), changed);
    let upload = site.upload("index.php", Source::new(b"new"), (false, false));
    assert_eq!(code(upload.await), changed);
    let upload = site.upload("wp-content", Source::new(b"new"), (true, false));
    assert_eq!(code(upload.await), changed);
    assert_eq!(code(site.make_folder("wp-content").await), changed);
    let moved = site.move_to("index.php", "wp-load.php").await;
    assert_eq!(code(moved), changed);
    assert_eq!(site.content(PAGE).unwrap(), OLD.as_bytes());
    site.assert_tidy(0);
}

#[tokio::test]
async fn an_upload_arrives_whole_and_can_be_stopped() {
    let site = Site::start(Habit::None).await;
    let video: Vec<u8> = (0..3_000_000_u32).map(|n| (n % 251) as u8).collect();
    let saved = site.upload("a.mp4", Source::new(&video), (false, false));
    assert_eq!(saved.await.unwrap().hash, hash(&video));
    let place = format!("{SITE}/a.mp4");
    assert!(site.content(&place).unwrap() == video);

    let mut source = Source::new(&video);
    source.stop = Some(context());
    let stopped = site.upload("index.php", source, (true, false)).await;
    assert_eq!(code(stopped), ErrorCode::Cancelled);
    assert_eq!(site.content(PAGE).unwrap(), OLD.as_bytes());
    site.assert_tidy(0);

    // A file that changes on this computer while it is sent.
    let mut source = Source::new(&video);
    source.size += 1;
    let cut = site.upload("index.php", source, (true, false)).await;
    assert_eq!(code(cut), ErrorCode::StorageFailed);
    site.assert_tidy(0);
}

#[tokio::test]
async fn nothing_changes_when_something_is_in_the_way() {
    let site = Site::start(Habit::None).await;
    let disk = &site.server.disk;
    let write = async || code(site.write("index.php", NEW, Some(OLD)).await);

    disk.lock().unwrap().is_full = true;
    assert_eq!(write().await, ErrorCode::FilesystemError);
    disk.lock().unwrap().is_full = false;

    let own = |uid, gid, rights| {
        let place = PAGE.as_bytes().to_vec();
        disk.lock().unwrap().about.insert(place, (uid, gid, rights));
    };
    own(33, ACCOUNT, 0o644);
    assert_eq!(write().await, ErrorCode::PermissionDenied);
    // The web server reads it through a group that the account isn't in.
    own(ACCOUNT, 33, 0o640);
    assert_eq!(write().await, ErrorCode::PermissionDenied);

    own(ACCOUNT, 33, 0o644);
    disk.lock().unwrap().locked.push(SITE.into());
    assert_eq!(write().await, ErrorCode::PermissionDenied);
    let made = site.make_folder("new").await;
    assert_eq!(code(made), ErrorCode::PermissionDenied);
    let deleted = site.delete("index.php", false).await;
    assert_eq!(code(deleted), ErrorCode::PermissionDenied);
    disk.lock().unwrap().locked.clear();

    site.history.fill_up();
    assert_eq!(write().await, ErrorCode::StorageFailed);
    let deleted = site.delete("index.php", false).await;
    assert_eq!(code(deleted), ErrorCode::StorageFailed);
    assert_eq!(site.content(PAGE).unwrap(), OLD.as_bytes());
    site.assert_tidy(0);
}

#[tokio::test]
async fn a_group_that_makes_no_difference_does_not_stop_a_change() {
    let site = Site::start(Habit::None).await;
    let place = PAGE.as_bytes().to_vec();
    let disk = &site.server.disk;
    let about = (ACCOUNT, 33, 0o644);
    disk.lock().unwrap().about.insert(place.clone(), about);
    site.write("index.php", NEW, Some(OLD)).await.unwrap();
    assert_eq!(disk.lock().unwrap().about[&place].2, 0o644);
}

#[tokio::test]
async fn links_never_lead_a_change_out_of_the_site() {
    let site = Site::start(Habit::None).await;
    let server = &site.server;
    server.put("/etc/secret.txt", Node::File(OLD.into()));
    server.put(format!("{SITE}/out"), Node::Link(b"/etc".to_vec()));
    let secret = Node::Link(b"/etc/secret.txt".to_vec());
    server.put(format!("{SITE}/secret"), secret);
    server.put(format!("{SITE}/home"), Node::Link(b"index.php".to_vec()));
    server.put(format!("{SITE}/old/out"), Node::Link(b"/etc".to_vec()));
    server.put(format!("{SITE}/old/a/b.txt"), Node::File(b"b".to_vec()));

    let outside = ErrorCode::PathOutsideRoot;
    let write = site.write("out/secret.txt", NEW, Some(OLD)).await;
    assert_eq!(code(write), outside);
    assert_eq!(
        code(site.write("secret", NEW, Some(OLD)).await),
        outside,
        "a link at the end counts too"
    );
    assert_eq!(code(site.write("out/new.txt", NEW, None).await), outside);
    assert_eq!(code(site.delete("out/secret.txt", false).await), outside);
    assert_eq!(code(site.make_folder("out/new").await), outside);
    let moved = site.move_to("index.php", "out/index.php").await;
    assert_eq!(code(moved), outside);
    for path in ["", "../x", "/etc/secret.txt"] {
        assert_eq!(
            code(site.delete(path, false).await),
            ErrorCode::InvalidInput
        );
    }
    site.assert_tidy(0);

    // Inside the site, the link stays and its file changes.
    site.write("home", NEW, Some(OLD)).await.unwrap();
    assert_eq!(site.content(PAGE).unwrap(), NEW.as_bytes());

    // Deleting takes the links and leaves what they lead to.
    let old = site.delete("old", false).await.unwrap().old.unwrap();
    site.delete("out", false).await.unwrap();
    assert!(!site.is_there(&format!("{SITE}/old")));
    assert!(!site.is_there(&format!("{SITE}/out")));
    assert_eq!(site.content("/etc/secret.txt").unwrap(), OLD.as_bytes());
    let entries = site.history.copy(old).unwrap().entries;
    let mut names: Vec<_> = entries
        .iter()
        .map(|(entry, content)| {
            let path = str::from_utf8(&entry.path).unwrap();
            (path, entry.kind.clone(), content.as_slice())
        })
        .collect();
    assert_eq!(names[0].0, "", "a folder comes before what is in it");
    names.sort_by_key(|entry| entry.0);
    let link = OldKind::Link {
        target: b"/etc".to_vec(),
    };
    assert_eq!(
        names,
        [
            ("", OldKind::Folder, &b""[..]),
            ("a", OldKind::Folder, b""),
            ("a/b.txt", OldKind::File, b"b"),
            ("out", link, b""),
        ]
    );
}

#[tokio::test]
async fn things_move_without_replacing_anything() {
    let site = Site::start(Habit::None).await;
    let server = &site.server;
    server.put(format!("{SITE}/a/b.txt"), Node::File(b"b".to_vec()));
    server.put(format!("{SITE}/a/self"), Node::Link(b"../a".to_vec()));
    site.make_folder("c d").await.unwrap();
    site.move_to("a", "c d/a").await.unwrap();
    assert_eq!(site.content(&format!("{SITE}/c d/a/b.txt")).unwrap(), b"b");
    // The link hides that this leads into the folder itself.
    server.put(format!("{SITE}/in"), Node::Link(b"c d/a".to_vec()));
    let moved = site.move_to("c d", "in/c").await;
    assert_eq!(code(moved), ErrorCode::InvalidInput);
    assert_eq!(
        code(site.move_to("missing", "x").await),
        ErrorCode::FileChanged
    );
    site.assert_tidy(0);
}

#[tokio::test]
async fn a_large_folder_goes_only_after_a_second_question() {
    let site = Site::start(Habit::None).await;
    let half = usize::try_from(LARGEST_COPY / 2 + 1).unwrap();
    for name in ["a", "b"] {
        let place = format!("{SITE}/videos/{name}.mp4");
        site.server.put(place, Node::File(vec![0; half]));
    }
    site.server.put(format!("{SITE}/videos/pipe"), Node::Pipe);
    let refused = site.delete("videos", false).await;
    assert_eq!(code(refused), ErrorCode::ConfirmationRequired);
    let done = site.delete("videos", true).await.unwrap();
    assert_eq!(done.old, None);
    assert!(!site.is_there(&format!("{SITE}/videos")));

    // One that can't be read can't be kept.
    let place = format!("{SITE}/closed/a.txt");
    site.server.put(&place, Node::File(vec![]));
    site.server.disk.lock().unwrap().closed.push(place.into());
    let refused = site.delete("closed", false).await;
    assert_eq!(code(refused), ErrorCode::ConfirmationRequired);
    site.delete("closed", true).await.unwrap();
    site.assert_tidy(0);
}

#[tokio::test]
async fn a_folder_that_can_only_go_partly_says_so() {
    let site = Site::start(Habit::None).await;
    for name in ["a/1.txt", "b/2.txt"] {
        let place = format!("{SITE}/old/{name}");
        site.server.put(place, Node::File(b"x".to_vec()));
    }
    let locked = format!("{SITE}/old/a").into_bytes();
    site.server.disk.lock().unwrap().locked.push(locked);
    let error = site.delete("old", false).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::PartialFailure);
    assert_eq!(error.effect, Effect::Partial);
    assert!(site.is_there(&format!("{SITE}/old/a/1.txt")));
    assert!(!site.is_there(&format!("{SITE}/old/b/2.txt")));
    assert_eq!(site.history.copies().len(), 1, "the copy has the lost part");
}

#[tokio::test]
async fn root_only_looks() {
    let mut site = Site::start(Habit::None).await;
    site.server.client.set("user", "root");
    site.session = site.server.client.open().await.unwrap();
    let asked = [FilesList::ID, FilesWrite::ID, FilesDelete::ID];
    let reports = site.session.probe(&asked, &context()).await.unwrap();
    let states: Vec<_> = reports.iter().map(|report| report.state).collect();
    let denied = CapabilityState::Denied;
    assert_eq!(states, [CapabilityState::Supported, denied, denied]);
    let denied = ErrorCode::PermissionDenied;
    assert_eq!(code(site.write("index.php", NEW, Some(OLD)).await), denied);
    assert_eq!(code(site.delete("index.php", false).await), denied);
    assert_eq!(site.content(PAGE).unwrap(), OLD.as_bytes());
}

/// Cuts the connection at every single request, before it arrives and before
/// its answer does.
#[tokio::test]
async fn a_cut_connection_leaves_the_old_file_or_the_new_one() {
    for habit in [Habit::None, Habit::NoSwitch] {
        for cut in [Cut::Before, Cut::After] {
            let mut at = 0;
            while !write_with_cut(habit, cut(at)).await {
                at += 1;
            }
            assert!(at > 15, "{at} requests are too few to have been counted");
        }
    }
}

/// Answers whether the change was done before the cut.
async fn write_with_cut(habit: Habit, cut: Cut) -> bool {
    let mut site = Site::start(habit).await;
    site.server.disk.lock().unwrap().cut = Some(cut);
    let written = site.write("index.php", NEW, Some(OLD)).await;
    site.server.disk.lock().unwrap().cut = None;

    let now = site.content(PAGE);
    let is_whole = |now: &[u8]| now == OLD.as_bytes() || now == NEW.as_bytes();
    // Only a server that can't switch leaves the place empty.
    let may_be_empty = habit == Habit::NoSwitch;
    assert!(now.as_deref().map_or(may_be_empty, is_whole), "{cut:?}");
    if let Err(error) = &written
        && error.effect == Effect::None
    {
        assert_eq!(now.unwrap(), OLD.as_bytes(), "{cut:?}");
        assert_eq!(site.history.copies(), [], "{cut:?}");
    }
    if written.is_ok() {
        assert_eq!(site.content(PAGE).unwrap(), NEW.as_bytes());
    }

    // The next change cleans up.
    site.session = site.server.client.open().await.unwrap();
    site.make_folder("after").await.unwrap();
    assert!(is_whole(&site.content(PAGE).unwrap()), "{cut:?}");
    let copies = site.history.copies().len();
    site.assert_tidy(copies);
    if site.content(PAGE).unwrap() == NEW.as_bytes() {
        assert_eq!(copies, 1, "{cut:?}");
    }
    written.is_ok()
}

#[tokio::test]
async fn a_cut_while_deleting_never_claims_that_nothing_happened() {
    for cut in [Cut::Before, Cut::After] {
        for at in 0.. {
            let site = Site::start(Habit::None).await;
            let place = format!("{SITE}/old/a.txt");
            site.server.put(&place, Node::File(b"a".to_vec()));
            site.server.disk.lock().unwrap().cut = Some(cut(at));
            match site.delete("old", false).await {
                Ok(_) => break,
                Err(error) if error.effect == Effect::None => {
                    assert!(site.is_there(&place), "{at}");
                    assert_eq!(site.history.copies(), []);
                }
                Err(_) => assert_eq!(site.history.copies().len(), 1),
            }
        }
    }
}

#[tokio::test]
async fn an_old_version_comes_back_and_the_new_one_is_kept() {
    let site = Site::start(Habit::None).await;
    let saved = site.write("index.php", NEW, Some(OLD)).await.unwrap();
    let old = saved.old.unwrap();
    let refused = site.put_back(old, "index.php", false).await;
    assert_eq!(code(refused), ErrorCode::FileChanged);
    let refused = site.put_back(old, "wp-load.php", true).await;
    assert_eq!(code(refused), ErrorCode::InvalidInput);
    assert_eq!(site.content(PAGE).unwrap(), NEW.as_bytes());
    site.assert_tidy(1);

    let done = site.put_back(old, "index.php", true).await.unwrap();
    assert_eq!(site.content(PAGE).unwrap(), OLD.as_bytes());
    let newer = serde_json::from_value(done["old"].clone()).unwrap();
    let newer = site.history.copy(newer).unwrap();
    assert_eq!(newer.entries[0].1, NEW.as_bytes());
    site.assert_tidy(2);

    // A deleted file has its rights again, and needs its folder.
    let place = format!("{SITE}/extra/a.txt");
    site.server.put(&place, Node::File(b"a".to_vec()));
    let about = (ACCOUNT, ACCOUNT, 0o600);
    let disk = &site.server.disk;
    disk.lock()
        .unwrap()
        .about
        .insert(place.clone().into(), about);
    let old = site
        .delete("extra/a.txt", false)
        .await
        .unwrap()
        .old
        .unwrap();
    site.delete("extra", true).await.unwrap();
    let refused = site.put_back(old, "extra/a.txt", false).await;
    assert_eq!(code(refused), ErrorCode::FilesystemError);
    site.make_folder("extra").await.unwrap();
    site.put_back(old, "extra/a.txt", false).await.unwrap();
    assert_eq!(site.content(&place).unwrap(), b"a");
    assert_eq!(site.rights(&place), 0o600);
}

/// A folder with everything that a copy can hold.
fn fill(site: &Site) -> Vec<(String, Node)> {
    let link = |to: &str| Node::Link(to.into());
    let file = |bytes: &[u8]| Node::File(bytes.to_vec());
    let nodes = [
        ("", Node::Folder),
        ("/a.php", file(b"<?php")),
        ("/empty", Node::Folder),
        ("/in/blank.txt", file(b"")),
        ("/in/large.zip", file(&vec![7; 1_500_000])),
        ("/in/near", link("../a.php")),
        ("/out", link("/var/log")),
    ];
    let mut all = Vec::new();
    for (name, node) in nodes {
        let place = format!("{SITE}/old{name}");
        site.server.put(&place, node.clone());
        all.push((place, node));
    }
    all
}

fn is_complete(site: &Site, all: &[(String, Node)]) -> bool {
    let disk = site.server.disk.lock().unwrap();
    let same = |(place, node): &(String, Node)| {
        let now = disk.nodes.get(place.as_bytes());
        // Compared as text, because a node has no other way.
        now.is_some_and(|now| format!("{now:?}") == format!("{node:?}"))
    };
    all.iter().all(same)
}

#[tokio::test]
async fn a_deleted_folder_comes_back_with_everything_in_it() {
    let site = Site::start(Habit::None).await;
    let all = fill(&site);
    let to_page = format!("{SITE}/old/in/complete");
    site.server.put(&to_page, Node::Link(PAGE.into()));
    let closed = format!("{SITE}/old/in");
    let about = (ACCOUNT, ACCOUNT, 0o550);
    let disk = &site.server.disk;
    disk.lock()
        .unwrap()
        .about
        .insert(closed.clone().into(), about);
    let old = site.delete("old", false).await.unwrap().old.unwrap();
    assert!(!site.is_there(&format!("{SITE}/old")));

    site.make_folder("old").await.unwrap();
    // A folder is never replaced, whatever the user agreed to.
    let refused = site.put_back(old, "old", true).await;
    assert_eq!(code(refused), ErrorCode::FileChanged);
    site.delete("old", true).await.unwrap();

    site.put_back(old, "old", false).await.unwrap();
    assert!(is_complete(&site, &all));
    assert_eq!(site.rights(&closed), 0o550);
    assert_eq!(site.rights(&format!("{SITE}/old/a.php")), 0o640);
    // Leads to the same file, also for an account that sees other paths.
    let now = site.server.disk.lock().unwrap().nodes[to_page.as_bytes()].clone();
    assert!(matches!(now, Node::Link(to) if to == b"../../index.php"));
    site.assert_tidy(1);

    let old = site.delete("old/out", false).await.unwrap().old.unwrap();
    site.put_back(old, "old/out", false).await.unwrap();
    assert!(is_complete(&site, &all));
}

#[tokio::test]
async fn a_full_disk_leaves_nothing_of_a_folder() {
    let site = Site::start(Habit::None).await;
    fill(&site);
    let old = site.delete("old", false).await.unwrap().old.unwrap();
    site.server.disk.lock().unwrap().is_full = true;
    let refused = site.put_back(old, "old", false).await;
    assert_eq!(code(refused), ErrorCode::FilesystemError);
    site.assert_tidy(1);
    assert!(!site.is_there(&format!("{SITE}/old")));
}

#[tokio::test]
async fn a_cut_never_leaves_a_part_of_a_folder_in_its_place() {
    let place = format!("{SITE}/old");
    for cut in [Cut::Before, Cut::After] {
        let mut at = 0;
        loop {
            let mut site = Site::start(Habit::None).await;
            for name in ["a.txt", "in/b.txt"] {
                site.server
                    .put(format!("{place}/{name}"), Node::File(b"x".to_vec()));
            }
            let old = site.delete("old", false).await.unwrap().old.unwrap();
            site.server.disk.lock().unwrap().cut = Some(cut(at));
            let done = site.put_back(old, "old", false).await;
            site.server.disk.lock().unwrap().cut = None;
            let is_back = site.is_there(&place);
            assert_eq!(is_back, site.is_there(&format!("{place}/a.txt")), "{at}");
            assert_eq!(is_back, site.is_there(&format!("{place}/in/b.txt")), "{at}");
            match &done {
                Ok(_) => assert!(is_back),
                Err(error) if error.effect == Effect::None => assert!(!is_back, "{at}"),
                Err(_) => {}
            }
            // The next change cleans up, also a folder.
            site.session = site.server.client.open().await.unwrap();
            site.make_folder("after").await.unwrap();
            site.assert_tidy(1);
            if done.is_ok() {
                break;
            }
            at += 1;
        }
        assert!(at > 15, "{at} requests are too few to have been counted");
    }
}
