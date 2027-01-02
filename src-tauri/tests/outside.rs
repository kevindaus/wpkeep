//! Looks at pretend websites from outside, with and without encryption.
// Post-quantum encryption makes no difference to a pretend website.
#![allow(clippy::unwrap_used, deprecated)]

use std::sync::Arc;

use rcgen::{CertificateParams, CertifiedIssuer, KeyPair};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::{TlsAcceptor, rustls};
use wpkeep::outside::{Visitor, builder};
use wpkeep_core::{health::Outside, operations::ErrorLog};

/// Answers `HEAD <path>` with the first line and headers that fit.
type Answers = Arc<dyn Fn(&str) -> String + Send + Sync>;

const FOUND: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n";
const PAGE: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=UTF-8\r\n\r\n";
const MISSING: &str = "HTTP/1.1 404 Not Found\r\n\r\n";

fn redirect(to: &str) -> String {
    format!("HTTP/1.1 301 Moved\r\nLocation: {to}\r\n\r\n")
}

async fn answer(mut stream: impl AsyncRead + AsyncWrite + Unpin, answers: &Answers) {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        let mut part = [0; 1024];
        match stream.read(&mut part).await {
            Ok(size) if size > 0 => request.extend_from_slice(&part[..size]),
            _ => return,
        }
    }
    let request = String::from_utf8(request).unwrap();
    // Nothing is ever downloaded.
    let path = request.strip_prefix("HEAD ").unwrap();
    assert!(!request.to_lowercase().contains("cookie"));
    let text = answers(path.split(' ').next().unwrap());
    let _ = stream.write_all(text.as_bytes()).await;
    let _ = stream.shutdown().await;
}

struct World {
    visitor: Visitor,
    home: String,
}

/// A site with this behaviour on its secure and its open port.
async fn site(
    secure: impl Fn(&str) -> String + Send + Sync + 'static,
    open: impl Fn(&str) -> String + Send + Sync + 'static,
) -> World {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let key = KeyPair::generate().unwrap();
    let mut about = CertificateParams::new(Vec::new()).unwrap();
    about.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let issuer = CertifiedIssuer::self_signed(about, key).unwrap();
    let key = KeyPair::generate().unwrap();
    let mut about = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
    about.not_before = rcgen::date_time_ymd(2026, 12, 1);
    about.not_after = rcgen::date_time_ymd(2037, 3, 1);
    let own = about.signed_by(&key, &issuer).unwrap();

    let key = rustls::pki_types::PrivateKeyDer::try_from(key.serialize_der()).unwrap();
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![own.der().clone()], key)
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let (secure, open): (Answers, Answers) = (Arc::new(secure), Arc::new(open));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            if let Ok(stream) = acceptor.accept(stream).await {
                answer(stream, &secure).await;
            }
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let open_port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            answer(stream, &open).await;
        }
    });

    let trusted = reqwest::Certificate::from_der(issuer.der()).unwrap();
    let client = builder().tls_certs_only([trusted]).no_proxy().build();
    World {
        visitor: Visitor::with(client.unwrap(), open_port),
        home: format!("https://localhost:{port}"),
    }
}

impl World {
    async fn look(&self, log: ErrorLog) -> Outside {
        let wordpress = format!("{}/wp", self.home);
        let seen = self.visitor.look(&self.home, Some(&wordpress), Some(log));
        seen.await.unwrap()
    }
}

#[tokio::test]
async fn a_certificate_says_when_it_ends() {
    let world = site(|_| PAGE.to_owned(), |_| redirect("https://localhost/")).await;
    let seen = world.look(ErrorLog::Off).await;
    let dates = seen.certificate.unwrap();
    assert_eq!(dates.from, rcgen::date_time_ymd(2026, 12, 1));
    assert_eq!(dates.until, rcgen::date_time_ymd(2037, 3, 1));
    assert_eq!(seen.leads_to_https, Some(true));
    assert_eq!(seen.log_is_public, Some(false));
}

#[tokio::test]
async fn the_open_address_is_followed_on_the_same_site_only() {
    for (answer, expected) in [
        (PAGE.to_owned(), Some(false)),
        (redirect("https://www.localhost/"), Some(true)),
        (redirect("http://another.test/"), None),
        (redirect("/"), None),
        ("HTTP/1.1 500 Error\r\n\r\n".to_owned(), None),
        (
            "HTTP/1.1 403 Forbidden\r\ncf-mitigated: challenge\r\n\r\n".to_owned(),
            None,
        ),
    ] {
        let given = answer.clone();
        let world = site(|_| PAGE.to_owned(), move |_| given.clone()).await;
        let seen = world.look(ErrorLog::Off).await;
        assert_eq!(seen.leads_to_https, expected, "{answer}");
    }
}

#[tokio::test]
async fn a_log_is_public_only_if_it_is_really_there() {
    for (answer, expected) in [
        (FOUND.to_owned(), Some(true)),
        (MISSING.to_owned(), Some(false)),
        ("HTTP/1.1 403 Forbidden\r\n\r\n".to_owned(), Some(false)),
        // A page about a missing file, without saying so.
        (PAGE.to_owned(), Some(false)),
        (redirect("/"), Some(false)),
        ("HTTP/1.1 405 No\r\n\r\n".to_owned(), None),
    ] {
        let given = answer.clone();
        let secure = move |path: &str| {
            if path == "/wp/wp-content/debug.log" {
                given.clone()
            } else {
                PAGE.to_owned()
            }
        };
        let world = site(secure, |_| MISSING.to_owned()).await;
        let seen = world.look(ErrorLog::Usual).await;
        assert_eq!(seen.log_is_public, expected, "{answer}");
        let elsewhere = world.look(ErrorLog::Elsewhere).await;
        assert_eq!(elsewhere.log_is_public, None);
    }
}

#[tokio::test]
async fn a_site_that_refuses_wpkeep_says_nothing_about_its_log() {
    let refuse = |_: &str| "HTTP/1.1 403 Forbidden\r\n\r\n".to_owned();
    let world = site(refuse, refuse).await;
    let seen = world.look(ErrorLog::Usual).await;
    assert_eq!(seen.log_is_public, None);
    assert_eq!(seen.leads_to_https, None);
    assert!(seen.certificate.is_some());
    // Its settings say that there is none.
    let off = world.look(ErrorLog::Off).await;
    assert_eq!(off.log_is_public, Some(false));
}

#[tokio::test]
async fn no_answer_says_nothing() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let client = builder().no_proxy().build().unwrap();
    let visitor = Visitor::with(client, port);
    let home = format!("https://127.0.0.1:{port}");
    assert_eq!(visitor.look(&home, None, Some(ErrorLog::Off)).await, None);
    assert_eq!(visitor.look("nonsense", None, None).await, None);
}
