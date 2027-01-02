//! Looks at a website as any visitor can, for what its settings don't show.
//! ADR 36 has the rules.

use std::time::Duration;

use reqwest::{Client, Response, StatusCode, Url, header, tls::TlsInfo};
use time::OffsetDateTime;
use wpkeep_core::{
    health::{Certificate, Outside},
    operations::ErrorLog,
};
use x509_parser::{certificate::X509Certificate, prelude::FromDer};

use crate::uptime::page;

const LONGEST_ANSWER: Duration = Duration::from_secs(15);
/// A site with its home page, another host and HTTPS needs two.
const MOST_REDIRECTS: usize = 4;

pub struct Visitor {
    client: Option<Client>,
    /// Where websites answer without encryption. Only tests change it.
    http_port: Option<u16>,
}

impl Default for Visitor {
    fn default() -> Self {
        let client = builder()
            .build()
            .inspect_err(|_| tracing::error!("certificates can't be read on this computer"))
            .ok();
        Self {
            client,
            http_port: None,
        }
    }
}

/// It follows no redirect by itself, because where one leads is the question.
pub fn builder() -> reqwest::ClientBuilder {
    page::builder("checks this site's health", LONGEST_ANSWER)
        .redirect(reqwest::redirect::Policy::none())
        .tls_info(true)
}

impl Visitor {
    #[must_use]
    pub const fn with(client: Client, http_port: u16) -> Self {
        Self {
            client: Some(client),
            http_port: Some(http_port),
        }
    }

    /// `home` is the address that the user entered, and `wordpress` where the
    /// site says that WordPress is. Nothing if WPKeep gets no answer, which
    /// can also mean that this computer is offline.
    pub async fn look(
        &self,
        home: &str,
        wordpress: Option<&str>,
        log: Option<ErrorLog>,
    ) -> Option<Outside> {
        let client = self.client.as_ref()?;
        let home = Url::parse(home).ok()?;
        let answer = client.head(home.clone()).send().await.ok()?;
        let log = async {
            match log? {
                ErrorLog::Off => Some(false),
                ErrorLog::Elsewhere => None,
                // It may refuse WPKeep alone, whatever WPKeep asks for.
                ErrorLog::Usual if is_refused(&answer) => None,
                ErrorLog::Usual => {
                    let file = "wp-content/debug.log";
                    is_open(client, page::wordpress_file(&home, wordpress, file)?).await
                }
            }
        };
        let secure = async {
            // Without HTTPS, this question makes no sense.
            if home.scheme() != "https" {
                return None;
            }
            leads_to_https(client, &home, self.http_port).await
        };
        let (leads_to_https, log_is_public) = tokio::join!(secure, log);
        Some(Outside {
            certificate: certificate(&answer),
            leads_to_https,
            log_is_public,
        })
    }
}

fn certificate(answer: &Response) -> Option<Certificate> {
    let info = answer.extensions().get::<TlsInfo>()?;
    let (_, certificate) = X509Certificate::from_der(info.peer_certificate()?).ok()?;
    let date = |seconds| OffsetDateTime::from_unix_timestamp(seconds).ok();
    Some(Certificate {
        from: date(certificate.validity().not_before.timestamp())?,
        until: date(certificate.validity().not_after.timestamp())?,
    })
}

/// Whether someone who types the address without `https://` ends up secure.
async fn leads_to_https(client: &Client, home: &Url, port: Option<u16>) -> Option<bool> {
    // Nobody can know where such a site answers without encryption.
    if port.is_none() && home.port().is_some() {
        return None;
    }
    let mut address = home.clone();
    address.set_scheme("http").ok()?;
    address.set_port(port).ok()?;
    for _ in 0..MOST_REDIRECTS {
        let answer = match client.head(address.clone()).send().await {
            Ok(answer) => answer,
            // Nothing answers without encryption, so nothing can be read.
            Err(error) if error.is_connect() => return Some(true),
            Err(_) => return None,
        };
        if is_stopped(&answer) {
            return None;
        }
        if let Some(next) = next(&answer) {
            if next.scheme() == "https" {
                return Some(true);
            }
            if !page::is_same_site(&next, home) {
                return None;
            }
            address = next;
        } else if answer.status().is_success() {
            return Some(false);
        } else {
            return None;
        }
    }
    None
}

/// Whether anyone can read this file. Asks only for the headers.
async fn is_open(client: &Client, mut file: Url) -> Option<bool> {
    let name = file.path().to_owned();
    for _ in 0..MOST_REDIRECTS {
        let answer = client.head(file.clone()).send().await.ok()?;
        if is_stopped(&answer) {
            return None;
        }
        if let Some(next) = next(&answer) {
            // Many sites send what they don't have to their home page.
            if next.path() != name || !page::is_same_site(&next, &file) {
                return Some(false);
            }
            file = next;
            continue;
        }
        return match answer.status() {
            // Some sites answer with a page whatever one asks for.
            status if status.is_success() => Some(!is_page(&answer)),
            StatusCode::UNAUTHORIZED
            | StatusCode::FORBIDDEN
            | StatusCode::NOT_FOUND
            | StatusCode::GONE => Some(false),
            _ => None,
        };
    }
    None
}

/// A firewall answered. Visitors may get something else.
fn is_stopped(answer: &Response) -> bool {
    answer.headers().contains_key("cf-mitigated")
        || answer.status() == StatusCode::TOO_MANY_REQUESTS
}

fn is_refused(answer: &Response) -> bool {
    is_stopped(answer)
        || matches!(
            answer.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        )
}

fn next(answer: &Response) -> Option<Url> {
    if !answer.status().is_redirection() {
        return None;
    }
    let location = answer.headers().get(header::LOCATION)?.to_str().ok()?;
    let next = answer.url().join(location).ok()?;
    matches!(next.scheme(), "http" | "https").then_some(next)
}

fn is_page(answer: &Response) -> bool {
    answer
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(|kind| kind.to_lowercase().starts_with("text/html"))
}
