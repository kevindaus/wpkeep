//! One request for a public page, and what its answer says.

use std::{error::Error, time::Duration};

use reqwest::{Client, ClientBuilder, Response, StatusCode, Url, header::HeaderMap};
use uuid::Uuid;

/// Reading the whole page lets the site finish and cache it. No normal page
/// is larger.
const MOST_BYTES: usize = 5_000_000;

/// What a visitor would see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    Page,
    /// The site answered, and what it said is a problem.
    Broken(String),
    /// The site answered, but perhaps only WPKeep gets this answer.
    Refused(String),
    /// No answer, which can also mean that this computer is offline.
    Nothing(String),
}

/// Nothing if this computer can't check certificates.
/// `purpose` tells the site's owner why WPKeep comes.
pub fn client(purpose: &str, longest_answer: Duration) -> Option<Client> {
    builder(purpose, longest_answer)
        .build()
        .inspect_err(|_| tracing::error!("websites can't be checked on this computer"))
        .ok()
}

/// What every request to a public page has in common.
pub fn builder(purpose: &str, longest_answer: Duration) -> ClientBuilder {
    // It lacks post-quantum encryption, which protects secrets for the future.
    // These requests hold none.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    // The updater does the same. The first one to come sets it for both.
    let _ = provider.install_default();
    Client::builder()
        .user_agent(format!("WPKeep/{} ({purpose})", env!("CARGO_PKG_VERSION")))
        .timeout(longest_answer)
        // An open connection could hide that the server's name is gone.
        .pool_max_idle_per_host(0)
}

/// Whether both are the same website, with or without `www`.
pub fn is_same_site(one: &Url, other: &Url) -> bool {
    let bare = |url: &Url| {
        url.host_str()
            .map(|host| host.trim_start_matches("www.").to_owned())
    };
    bare(one) == bare(other)
}

/// Where a file of WordPress is on the website. Only the folder is taken from
/// what WordPress says. A site isn't trusted, and must not send WPKeep to
/// another server.
pub fn wordpress_file(home: &Url, wordpress: Option<&str>, file: &str) -> Option<Url> {
    let mut address = home.clone();
    if !matches!(address.scheme(), "http" | "https") {
        return None;
    }
    let folder = wordpress
        .and_then(|other| Url::parse(other).ok())
        .filter(|other| is_same_site(other, home))
        .map_or_else(|| home.path().to_owned(), |other| other.path().to_owned());
    address.set_path(&format!("{}/{file}", folder.trim_end_matches('/')));
    address.set_query(None);
    address.set_fragment(None);
    Some(address)
}

/// The same page at an address that no cache knows, because a stored page
/// would hide that the site is broken. WordPress ignores the addition.
pub fn past_caches(address: &str) -> String {
    let Ok(mut page) = Url::parse(address) else {
        return address.to_owned();
    };
    let random = Uuid::new_v4().simple().to_string();
    page.query_pairs_mut().append_pair("wpkeep-check", &random);
    page.into()
}

/// Asks for a page without a login, a cookie or anything about the user.
pub async fn look(client: &Client, address: &str) -> Seen {
    match client.get(address).send().await {
        Ok(answer) => read(answer).await,
        Err(error) if error.is_redirect() => {
            Seen::Broken("Its pages send visitors in a circle.".to_owned())
        }
        Err(error) => Seen::Nothing(no_answer(&error).to_owned()),
    }
}

/// Whether anything answers there. What it says doesn't matter.
pub async fn answers(client: &Client, address: &str) -> bool {
    client.head(address).send().await.is_ok()
}

async fn read(mut answer: Response) -> Seen {
    if let Some(problem) = judge(answer.status(), answer.headers()) {
        return problem;
    }
    // WordPress sends visitors here when its settings or tables are missing.
    let path = answer.url().path();
    if ["/wp-admin/install.php", "/wp-admin/setup-config.php"]
        .iter()
        .any(|setup| path.ends_with(setup))
    {
        return Seen::Broken(
            "WordPress asks to be installed. Its database may be empty.".to_owned(),
        );
    }
    let mut size = 0;
    while size < MOST_BYTES {
        match answer.chunk().await {
            Ok(Some(part)) => size += part.len(),
            Ok(None) if size == 0 => return Seen::Broken("Its home page is blank.".to_owned()),
            Ok(None) => break,
            Err(_) => return Seen::Nothing("Its home page stops halfway.".to_owned()),
        }
    }
    Seen::Page
}

/// Nothing if the answer is a page.
fn judge(status: StatusCode, headers: &HeaderMap) -> Option<Seen> {
    let code = status.as_u16();
    // Cloudflare asks the visitor to prove that they are human.
    if headers.contains_key("cf-mitigated") {
        return Some(Seen::Refused(format!(
            "Its firewall stopped the check (error {code}). Visitors may still see the site."
        )));
    }
    Some(match code {
        200..=299 => return None,
        404 | 410 => Seen::Broken(format!("Its home page wasn't found (error {code}).")),
        503 => Seen::Broken("It's closed for maintenance or too busy (error 503).".to_owned()),
        500..=599 => Seen::Broken(format!("Visitors see an error (error {code}).")),
        401 => Seen::Refused("It asks visitors for a password (error 401).".to_owned()),
        429 => Seen::Refused("It says that this computer asks too often (error 429).".to_owned()),
        _ => Seen::Refused(format!(
            "It refused the check (error {code}). Visitors may still see the site."
        )),
    })
}

pub fn no_answer(error: &reqwest::Error) -> &'static str {
    if let Some(problem) = certificate_problem(error) {
        problem
    } else if error.is_timeout() {
        "It takes too long to answer."
    } else if error.is_dns() {
        "Its address couldn't be found."
    } else {
        "Its server can't be reached."
    }
}

fn certificate_problem(error: &reqwest::Error) -> Option<&'static str> {
    use rustls::{CertificateError, Error::InvalidCertificate};

    let mut next: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(error) = next {
        match error.downcast_ref::<rustls::Error>() {
            Some(InvalidCertificate(
                CertificateError::Expired | CertificateError::ExpiredContext { .. },
            )) => return Some("Its certificate has expired, so browsers warn visitors."),
            Some(InvalidCertificate(_)) => {
                return Some("Its certificate isn't valid, so browsers warn visitors.");
            }
            Some(_) => return Some("It couldn't set up a secure connection."),
            // An I/O error doesn't name what it wraps as its source.
            None => {
                next = match error.downcast_ref::<std::io::Error>() {
                    Some(error) => error.get_ref().map(|inner| inner as _),
                    None => error.source(),
                }
            }
        }
    }
    None
}
