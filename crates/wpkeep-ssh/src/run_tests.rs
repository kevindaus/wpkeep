//! Runs commands on the test server. These tests are inside the crate because
//! other crates must not be able to run a command.

use std::time::{Duration, Instant};

use wpkeep_core::contracts::{Effect, ErrorCode, Result};

use crate::{
    SshConnection,
    command::{Command, Owner},
    run::{Output, QUOTING_CHECK},
    support::{Client, Ending, Reply, TestServer, context, password},
};

const LIMIT: Duration = Duration::from_secs(20);

fn says(text: &str) -> Reply {
    Reply {
        stdout: text.as_bytes().to_vec(),
        ..Reply::default()
    }
}

/// A server where the login is account `id`. Other commands go to `shell`.
async fn server(id: u32, shell: impl Fn(&str) -> Reply + Send + Sync + 'static) -> TestServer {
    TestServer::with_shell(move |line| {
        if line.starts_with("printf ") {
            says(&format!("Welcome!\n{QUOTING_CHECK}{id}\nBye\n"))
        } else {
            shell(line)
        }
    })
    .await
}

async fn connect(server: &TestServer) -> SshConnection {
    let mut client = Client::new(server.address);
    client.use_password(&password());
    client.accept_server().await;
    client.open().await.unwrap()
}

async fn run(connection: &SshConnection) -> Result<Output> {
    connection
        .run(&Command::tool("date"), &context(LIMIT))
        .await
}

fn code(result: Result<Output>) -> ErrorCode {
    result.err().unwrap().code
}

async fn eventually(server: &TestServer, stopped: usize) {
    let start = Instant::now();
    while server.commands().stopped != stopped {
        assert!(start.elapsed() < Duration::from_secs(5), "nothing stopped");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn output_errors_and_the_exit_code_come_back() {
    let server = server(1000, |_| Reply {
        stdout: b"out".to_vec(),
        stderr: vec![b'e'; 100 * 1024],
        ending: Ending::Exit(3),
    })
    .await;
    let connection = connect(&server).await;
    let output = run(&connection).await.unwrap();
    assert_eq!(output.stdout, b"out");
    assert_eq!(output.stderr.len(), 64 * 1024);
    assert_eq!(output.exit_code, Some(3));

    // The account is checked once.
    run(&connection).await.unwrap();
    let lines = server.commands().lines;
    assert_eq!(lines.len(), 3);
    assert!(
        lines[1..]
            .iter()
            .all(|line| line.ends_with(" wpkeep 'date'"))
    );
    assert_eq!(server.commands().stopped, 0);
}

#[tokio::test]
async fn a_cancelled_or_late_command_is_stopped() {
    let server = server(1000, |_| Reply {
        ending: Ending::Hangs,
        ..Reply::default()
    })
    .await;
    let connection = connect(&server).await;

    let late = context(Duration::from_millis(300));
    let error = connection.run(&Command::tool("date"), &late).await;
    let error = error.err().unwrap();
    assert_eq!(error.code, ErrorCode::OperationTimedOut);
    assert_eq!(error.effect, Effect::None);
    eventually(&server, 1).await;

    let cancelled = context(LIMIT);
    let cancel = cancelled.cancel.clone();
    let command = Command::tool("date");
    let (result, ()) = tokio::join!(connection.run(&command, &cancelled), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.cancel();
    });
    assert_eq!(code(result), ErrorCode::Cancelled);
    eventually(&server, 2).await;
}

#[tokio::test]
async fn endless_output_is_cut_off() {
    let server = server(1000, |_| Reply {
        stdout: vec![b'x'; 5 * 1024 * 1024],
        ending: Ending::Hangs,
        ..Reply::default()
    })
    .await;
    let connection = connect(&server).await;
    assert_eq!(code(run(&connection).await), ErrorCode::InvalidResponse);
    eventually(&server, 1).await;
}

#[tokio::test]
async fn a_command_without_a_clear_ending_is_never_a_success() {
    let server_killed = server(1000, |_| Reply {
        ending: Ending::Killed,
        ..says("half an ans")
    })
    .await;
    let connection = connect(&server_killed).await;
    assert_eq!(run(&connection).await.unwrap().exit_code, None);

    let server_silent = server(1000, |_| Reply {
        ending: Ending::Silence,
        ..says("half an ans")
    })
    .await;
    let connection = connect(&server_silent).await;
    assert_eq!(code(run(&connection).await), ErrorCode::ConnectionLost);
}

#[tokio::test]
async fn an_account_without_a_usable_shell_is_explained() {
    for reply in [
        Reply {
            ending: Ending::NotAllowed,
            ..Reply::default()
        },
        Reply {
            ending: Ending::Exit(1),
            ..says("This service allows sftp connections only.\n")
        },
        // A shell with other rules for quotes.
        says("wpkeep:'\"\\ /home/site uid=1000 !! *:1000\n"),
    ] {
        let server = TestServer::with_shell(move |_| reply.clone()).await;
        let connection = connect(&server).await;
        assert_eq!(code(run(&connection).await), ErrorCode::Unsupported);
        assert!(server.commands().lines.len() <= 1);
    }
}

#[tokio::test]
async fn at_most_four_commands_run_at_once() {
    let server = server(1000, |_| says("ok")).await;
    let connection = std::sync::Arc::new(connect(&server).await);
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let connection = connection.clone();
        tasks.spawn(async move { run(&connection).await.map(|output| output.stdout) });
    }
    while let Some(result) = tasks.join_next().await {
        assert_eq!(result.unwrap().unwrap(), b"ok");
    }
    let most = server.commands().most_at_once;
    assert!((2..=4).contains(&most), "{most}");
}

#[tokio::test]
async fn root_never_runs_a_sites_code() {
    let server = server(0, |line| {
        if line.contains("'stat'") {
            says("Welcome!\nowner:site:\nowner:site:\n")
        } else {
            says("ok")
        }
    })
    .await;
    let connection = connect(&server).await;
    let command = Command::site_code("wp", "/srv").unwrap();
    let refused = connection.run(&command, &context(LIMIT)).await;
    assert_eq!(code(refused), ErrorCode::PermissionDenied);
    assert_eq!(server.commands().lines.len(), 1, "only the check ran");

    let owner = connection
        .owner_to_use("/srv/site", &context(LIMIT))
        .await
        .unwrap();
    assert_eq!(owner, Owner::new("site"));
    let command = command.owned_by(owner);
    connection.run(&command, &context(LIMIT)).await.unwrap();
    let lines = server.commands().lines;
    assert!(lines[1].ends_with("'/srv/site/' '/srv/site/wp-load.php'"));
    assert!(lines[2].contains("'runuser' '-u' 'site' '--'"));
}

#[tokio::test]
async fn an_unclear_owner_is_refused() {
    for (folder, file, allowed) in [
        ("site", "site", true),
        ("root", "www-data", true),
        ("root", "root", false),
        ("site", "root", false),
        // Somebody else's file in this site's folder.
        ("site", "other", false),
        ("UNKNOWN", "UNKNOWN", false),
    ] {
        let text = format!("owner:{folder}:\nowner:{file}:\n");
        let server = server(0, move |_| says(&text)).await;
        let connection = connect(&server).await;
        let owner = connection.owner_to_use("/srv/site", &context(LIMIT)).await;
        match owner {
            Ok(owner) => assert!(allowed && owner == Owner::new(file), "{folder} {file}"),
            Err(error) => {
                assert!(!allowed, "{folder} {file}");
                assert_eq!(error.code, ErrorCode::PermissionDenied);
            }
        }
    }
}

#[tokio::test]
async fn a_normal_login_needs_no_switching() {
    let server = server(1000, |_| says("ok")).await;
    let connection = connect(&server).await;
    let owner = connection.owner_to_use("/srv/site", &context(LIMIT)).await;
    assert_eq!(owner.unwrap(), None);
    let command = Command::site_code("wp", "/srv").unwrap();
    connection.run(&command, &context(LIMIT)).await.unwrap();
}
