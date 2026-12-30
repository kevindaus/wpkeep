#![allow(clippy::unwrap_used)]

mod support;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::json;
use support::{Disk, Habit, Node, TestServer, context, password};
use wpkeep_core::{
    contracts::{AdapterSession, ErrorCode, FileSink, Operation, OperationId, Result, RunContext},
    operations::{
        FileText, FilesDownload, FilesDownloadOutput, FilesRead, FilesReadPrivate, LARGEST_TEXT,
    },
};

const SITE: &str = "/home/site/public_html";

async fn read(session: &dyn AdapterSession, how: OperationId, path: &str) -> Result<FileText> {
    let value = session
        .run(&how, json!({ "path": path }), &context())
        .await?;
    Ok(serde_json::from_value(value).unwrap())
}

#[derive(Default)]
struct Sink {
    bytes: Mutex<Vec<u8>>,
    /// Imitates a user who stops after the first part.
    stop: Option<RunContext>,
}

#[async_trait]
impl FileSink for Sink {
    async fn expect(&self, _: u64) -> Result<()> {
        Ok(())
    }

    async fn write(&self, data: Vec<u8>) -> Result<()> {
        self.bytes.lock().unwrap().extend(data);
        if let Some(context) = &self.stop {
            context.cancel.cancel();
        }
        Ok(())
    }
}

async fn download(
    session: &dyn AdapterSession,
    path: &str,
    sink: &Arc<Sink>,
    mut context: RunContext,
) -> Result<FilesDownloadOutput> {
    context.download = Some(sink.clone());
    let input = json!({ "path": path });
    let value = session.run(&FilesDownload::ID, input, &context).await?;
    Ok(serde_json::from_value(value).unwrap())
}

fn everything_is_closed(disk: &Mutex<Disk>) -> bool {
    disk.lock().unwrap().open == 0
}

#[tokio::test]
async fn a_text_is_shown_and_other_files_are_not() {
    let server = TestServer::start(Habit::None).await;
    let long = "Zeile mit é\r\n".repeat(60_000);
    server.put(format!("{SITE}/long.txt"), Node::File(long.clone().into()));
    server.put(format!("{SITE}/empty.txt"), Node::File(vec![]));
    server.put(format!("{SITE}/photo.jpg"), Node::File(vec![0xff, 0xd8, 0]));
    server.put(format!("{SITE}/zero.txt"), Node::File(b"a\0b".to_vec()));
    server.put(
        format!("{SITE}/most.txt"),
        Node::File(vec![b'a'; LARGEST_TEXT]),
    );
    server.put(
        format!("{SITE}/more.txt"),
        Node::File(vec![b'a'; LARGEST_TEXT + 1]),
    );
    server.put(format!("{SITE}/pipe"), Node::Pipe);
    let session = server.client.open().await.unwrap();
    let read = |path| read(session.as_ref(), FilesRead::ID, path);

    assert_eq!(read("long.txt").await.unwrap().text.unwrap(), long);
    let empty = read("empty.txt").await.unwrap();
    assert_eq!(empty.text.unwrap(), "");
    assert!(empty.hash.starts_with("e3b0c44298fc1c14"));
    assert_eq!(read("photo.jpg").await.unwrap().text, None);
    assert_eq!(read("zero.txt").await.unwrap().text, None);
    assert!(read("most.txt").await.unwrap().text.is_some());
    for refused in ["more.txt", "pipe", "wp-content", ""] {
        let error = read(refused).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput, "{refused}");
    }
    let missing = read("missing.txt").await.unwrap_err();
    assert_eq!(missing.code, ErrorCode::FilesystemError);
}

#[tokio::test]
async fn secrets_are_only_shown_when_asked_for() {
    let server = TestServer::start(Habit::None).await;
    // The name says nothing, but the file behind it does.
    server.put(
        format!("{SITE}/notes.txt"),
        Node::Link(b"wp-config.php".to_vec()),
    );
    server.put("/etc/wp-config.php", Node::File(b"x".to_vec()));
    server.put(
        format!("{SITE}/out.txt"),
        Node::Link(b"/etc/wp-config.php".to_vec()),
    );
    let session = server.client.open().await.unwrap();

    for path in ["wp-config.php", "notes.txt"] {
        let error = read(session.as_ref(), FilesRead::ID, path)
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfirmationRequired);
        assert!(!format!("{error:?}").contains(&password()));
        let sink = Arc::default();
        let error = download(session.as_ref(), path, &sink, context()).await;
        assert_eq!(error.unwrap_err().code, ErrorCode::ConfirmationRequired);
        assert!(sink.bytes.lock().unwrap().is_empty());

        let shown = read(session.as_ref(), FilesReadPrivate::ID, path)
            .await
            .unwrap();
        assert!(!format!("{shown:?}").contains(&password()));
        assert!(shown.text.unwrap().contains(&password()));
    }
    for how in [FilesRead::ID, FilesReadPrivate::ID] {
        let error = read(session.as_ref(), how, "out.txt").await.unwrap_err();
        assert_eq!(error.code, ErrorCode::PathOutsideRoot);
    }
}

#[tokio::test]
async fn a_large_file_arrives_whole_and_can_be_stopped() {
    let server = TestServer::start(Habit::None).await;
    let video: Vec<u8> = (0..5_000_000_u32).map(|n| (n % 251) as u8).collect();
    server.put(format!("{SITE}/video.mp4"), Node::File(video.clone()));
    server.put(format!("{SITE}/empty"), Node::File(vec![]));
    let session = server.client.open().await.unwrap();

    let sink = Arc::new(Sink::default());
    let done = download(session.as_ref(), "video.mp4", &sink, context()).await;
    assert_eq!(done.unwrap().bytes, 5_000_000);
    assert!(*sink.bytes.lock().unwrap() == video);
    let done = download(session.as_ref(), "empty", &Arc::default(), context()).await;
    assert_eq!(done.unwrap().bytes, 0);

    let context = context();
    let sink = Arc::new(Sink {
        stop: Some(context.clone()),
        ..Sink::default()
    });
    let error = download(session.as_ref(), "video.mp4", &sink, context).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::Cancelled);
    assert!(sink.bytes.lock().unwrap().len() < 5_000_000);

    // The connection still works, and nothing stays open on the server.
    let read = read(session.as_ref(), FilesRead::ID, "wp-load.php").await;
    assert_eq!(read.unwrap().text.unwrap(), "<?php");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(everything_is_closed(&server.disk));
}
