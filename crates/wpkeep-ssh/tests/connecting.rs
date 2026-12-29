#![allow(clippy::unwrap_used)]

mod support;

use std::time::Duration;

use russh::keys::Algorithm;
use support::{Client, Rule, TestServer, context, key, password};
use tokio::{io::AsyncReadExt, io::AsyncWriteExt, net::TcpListener};
use wpkeep_core::contracts::{ErrorCode, UserAction};
use wpkeep_testkit::SECRET_MARKER;

#[tokio::test]
async fn an_unknown_server_waits_for_the_user_and_sees_no_login() {
    let server = TestServer::start(Rule::Usual, &["ed25519"]).await;
    let mut client = Client::new(server.address);
    client.use_password(&password());

    let error = client.error().await;
    assert_eq!(error.code, ErrorCode::HostKeyUnknown);
    assert_eq!(error.action, Some(UserAction::ConfirmHostKey));
    let waiting = client.host_keys.waiting(&client.server()).unwrap();
    let expected = key("ed25519")
        .public_key()
        .fingerprint(russh::keys::HashAlg::Sha256)
        .to_string();
    assert_eq!(waiting.fingerprint, expected);

    let address = client.server();
    let other = client.host_keys.accept(&address, "SHA256:other").await;
    assert_eq!(other.unwrap_err().code, ErrorCode::InvalidInput);
    assert_eq!(client.error().await.code, ErrorCode::HostKeyUnknown);
    assert!(server.logins().is_empty());

    client.accept_server().await;
    assert!(client.host_keys.waiting(&client.server()).is_none());
    let connection = client.open().await.unwrap();
    assert!(!connection.is_closed());
    assert_eq!(server.logins(), ["password for site"]);
}

#[tokio::test]
async fn a_changed_server_is_refused_and_sees_no_login() {
    let server = TestServer::start(Rule::Usual, &["ed25519"]).await;
    let mut client = Client::new(server.address);
    client.use_password(&password());
    client.accept_server().await;

    let address = server.address.to_string();
    drop(server);
    // The second one has another kind of key only.
    for other in ["ed25519_other", "ecdsa"] {
        let server = restart(&address, &[other]).await;
        let error = client.error().await;
        assert_eq!(error.code, ErrorCode::HostKeyChanged, "{other}");
        assert!(!error.may_try_again(true));
        assert!(server.logins().is_empty());
    }

    let server = restart(&address, &["ed25519_other"]).await;
    client.accept_server().await;
    client.open().await.unwrap();
    assert_eq!(server.logins().len(), 1);
}

/// The old server's port can take a moment to become free.
async fn restart(address: &str, host_keys: &[&str]) -> TestServer {
    for _ in 0..100 {
        if TcpListener::bind(address).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    TestServer::start_at(address, Rule::Usual, host_keys, None).await
}

#[tokio::test]
async fn a_server_with_several_keys_causes_no_false_alarm() {
    let only_rsa = TestServer::start(Rule::Usual, &["rsa"]).await;
    let mut client = Client::new(only_rsa.address);
    client.use_password(&password());
    client.accept_server().await;
    client.open().await.unwrap();

    // The server gains a key that WPKeep would normally prefer.
    let address = only_rsa.address.to_string();
    drop(only_rsa);
    let _server = restart(&address, &["ed25519", "rsa"]).await;
    client.open().await.unwrap();
}

#[tokio::test]
async fn a_server_with_only_unsafe_signatures_is_refused() {
    let old = Some(vec![Algorithm::Rsa { hash: None }]);
    let server = TestServer::start_at("127.0.0.1:0", Rule::Usual, &["rsa"], old).await;
    let mut client = Client::new(server.address);
    client.use_password(&password());
    let error = client.error().await;
    assert_eq!(error.code, ErrorCode::Unsupported);
    assert!(!error.may_try_again(true));
}

#[tokio::test]
async fn every_kind_of_login_works() {
    for (rule, login, seen) in [
        (Rule::Usual, "", "password for site"),
        (Rule::Questions, "", "1 answers for site"),
        (Rule::Usual, "ed25519", "ssh-ed25519 for site"),
        (Rule::Usual, "ecdsa", "ecdsa-sha2-nistp256 for site"),
        (Rule::Usual, "rsa", "rsa-sha2-512 for site"),
    ] {
        let server = TestServer::start(rule, &["ed25519"]).await;
        let mut client = Client::new(server.address);
        if login.is_empty() {
            client.use_password(&password());
        } else {
            client.use_key(login);
        }
        client.accept_server().await;
        let connection = client.open().await.unwrap();
        assert_eq!(server.logins(), [seen]);
        connection.close().await;
        connection.close().await;
    }
}

#[tokio::test]
async fn a_refused_login_is_tried_once() {
    for rule in [Rule::Usual, Rule::Questions, Rule::HangsUp] {
        let server = TestServer::start(rule, &["ed25519"]).await;
        let mut client = Client::new(server.address);
        client.use_password(&format!("{SECRET_MARKER}-wrong"));
        client.accept_server().await;
        let error = client.error().await;
        assert_eq!(error.code, ErrorCode::AuthRejected);
        assert_eq!(error.action, Some(UserAction::UpdateCredentials));
        assert!(!error.may_try_again(true));
        assert_eq!(server.logins().len(), 1);
        let hung_up = error.message.contains("ended during login");
        assert_eq!(hung_up, rule == Rule::HangsUp, "{}", error.message);
    }

    let server = TestServer::start(Rule::Usual, &["ed25519"]).await;
    let mut client = Client::new(server.address);
    client.use_key("ed25519_other");
    client.accept_server().await;
    assert_eq!(client.error().await.code, ErrorCode::AuthRejected);
    assert_eq!(server.logins().len(), 1);
}

#[tokio::test]
async fn a_second_login_step_is_explained_and_not_guessed_at() {
    for rule in [Rule::TwoMethods, Rule::PasswordAndCode] {
        let server = TestServer::start(rule, &["ed25519"]).await;
        let mut client = Client::new(server.address);
        client.use_password(&password());
        client.accept_server().await;
        let error = client.error().await;
        assert_eq!(error.code, ErrorCode::AuthRejected);
        assert!(error.message.contains("second login step"));
        // The password is not given away together with an unknown question.
        let expected = usize::from(rule == Rule::TwoMethods);
        assert_eq!(server.logins().len(), expected);
    }
}

#[tokio::test]
async fn a_server_that_refuses_passwords_never_receives_one() {
    let server = TestServer::start(Rule::KeysOnly, &["ed25519"]).await;
    let mut client = Client::new(server.address);
    client.use_password(&password());
    client.accept_server().await;
    let error = client.error().await;
    assert_eq!(error.code, ErrorCode::AuthRejected);
    assert!(error.message.contains("Use a private key"));
    assert!(server.logins().is_empty());
}

#[tokio::test]
async fn sites_on_one_server_share_its_key_but_never_their_logins() {
    let server = TestServer::start(Rule::Usual, &["ed25519"]).await;
    let mut first = Client::new(server.address);
    first.use_password(&password());
    first.accept_server().await;

    let mut second = Client::sharing(server.address, first.host_keys.clone());
    second.logins = std::mem::take(&mut first.logins);
    second.borrow_login(first.profile.credential.unwrap());
    assert_eq!(
        second.error().await.code,
        ErrorCode::CredentialScopeMismatch
    );
    assert!(server.logins().is_empty());

    second.use_password(&password());
    second.open().await.unwrap();
}

#[tokio::test]
async fn nothing_is_contacted_without_a_usable_login() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = Client::new(listener.local_addr().unwrap());
    assert_eq!(client.error().await.code, ErrorCode::CredentialNotFound);
    let contacted = tokio::time::timeout(Duration::from_millis(200), listener.accept());
    assert!(contacted.await.is_err());
}

#[tokio::test]
async fn a_server_that_cannot_be_reached_is_a_network_problem() {
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap()
    };
    let mut client = Client::new(closed);
    client.use_password(&password());
    assert_eq!(client.error().await.code, ErrorCode::ConnectionLost);

    let host = "no-such-server.invalid".to_owned();
    client.profile.settings.insert("host".to_owned(), host);
    let error = client.error().await;
    assert_eq!(error.code, ErrorCode::DnsFailed);
    assert!(error.may_try_again(false));
}

#[tokio::test]
async fn something_that_is_not_ssh_is_refused() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = Client::new(listener.local_addr().unwrap());
    client.use_password(&password());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
    });
    assert_eq!(client.error().await.code, ErrorCode::ConnectionLost);
}

#[tokio::test]
async fn a_silent_server_runs_into_the_limit_and_is_let_go() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = Client::new(listener.local_addr().unwrap());
    client.use_password(&password());

    // Silent from the start, and silent after the greeting.
    for greeting in [&b""[..], b"SSH-2.0-Silent\r\n"] {
        let context = context(Duration::from_millis(300));
        let (result, mut stream) = tokio::join!(client.open_within(&context), async {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.write_all(greeting).await.unwrap();
            stream
        });
        let Err(error) = result else {
            panic!("a silent server can't be connected");
        };
        assert_eq!(error.code, ErrorCode::OperationTimedOut);
        let mut received = Vec::new();
        let end = stream.read_to_end(&mut received);
        let ended = tokio::time::timeout(Duration::from_secs(5), end).await;
        assert!(ended.is_ok(), "the connection must be closed");
    }
}

#[tokio::test]
async fn a_lost_connection_is_noticed() {
    let server = TestServer::start(Rule::Usual, &["ed25519"]).await;
    let mut client = Client::new(server.address);
    client.use_password(&password());
    client.accept_server().await;
    let connection = client.open().await.unwrap();
    connection.close().await;
    for _ in 0..100 {
        if connection.is_closed() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the connection should be closed");
}
