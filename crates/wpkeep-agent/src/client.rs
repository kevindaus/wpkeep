//! Sends one signed request and reads its answer.

use std::time::Duration;

use ed25519_dalek::VerifyingKey;
use reqwest::{Certificate, Client, redirect::Policy};
use serde_json::{Value, json};
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;
use wpkeep_core::contracts::{
    AgentId, ErrorCode, OperationId, Result, RunId, SignatureAlgorithm, Signer, WpKeepError,
};

use crate::{
    answer::{Received, read},
    errors,
    signing::{Request, encode},
};

const CONNECT_LIMIT: Duration = Duration::from_secs(15);
/// The agent refuses larger requests.
const MOST_SENT: usize = 1_000_000;
const PROTOCOL: &str = "1";

/// Where an agent is.
#[derive(Clone, Debug)]
pub struct AgentPlace {
    url: Url,
    agent: AgentId,
}

impl AgentPlace {
    pub fn new(url: &str, agent: AgentId) -> Result<Self> {
        let url =
            Url::parse(url).map_err(|_| invalid("The agent's address isn't a web address."))?;
        if url.scheme() != "https" {
            return Err(invalid("The agent's address must start with https://."));
        }
        if url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(invalid(
                "The agent's address may only have a name and a path.",
            ));
        }
        Ok(Self { url, agent })
    }

    /// `site` is the web address of the folder that WordPress is in.
    pub fn beside(site: &str, folder: &str, agent: AgentId) -> Result<Self> {
        Self::new(
            &format!("{}/{folder}/agent.php", site.trim_end_matches('/')),
            agent,
        )
    }

    pub(crate) fn url(&self) -> &Url {
        &self.url
    }

    pub(crate) fn agent(&self) -> AgentId {
        self.agent
    }

    /// The name of the agent's folder on the site.
    pub(crate) fn folder(&self) -> &str {
        let mut parts = self.url.path().rsplit('/');
        parts.next();
        parts.next().unwrap_or_default()
    }

    pub(crate) fn host(&self) -> &str {
        self.url.host_str().unwrap_or_default()
    }
}

/// Where an agent is, and how to recognise it.
#[derive(Clone, Debug)]
pub struct AgentAddress {
    place: AgentPlace,
    key: VerifyingKey,
}

impl AgentAddress {
    /// `key` is the public key that the agent signs its answers with.
    pub fn new(place: AgentPlace, key: &[u8]) -> Result<Self> {
        let key = key
            .try_into()
            .ok()
            .and_then(|key| VerifyingKey::from_bytes(key).ok())
            .filter(|key| !key.is_weak())
            .ok_or_else(|| invalid("The agent's key isn't valid."))?;
        Ok(Self { place, key })
    }

    pub(crate) fn place(&self) -> &AgentPlace {
        &self.place
    }

    pub(crate) fn key(&self) -> &VerifyingKey {
        &self.key
    }
}

fn invalid(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, message)
}

/// What to ask an agent.
#[derive(Clone, Debug)]
pub struct Call {
    pub operation: OperationId,
    pub version: u32,
    /// Stays the same when a request is tried again.
    pub run: RunId,
    pub input: Value,
}

#[derive(Clone)]
pub struct AgentClient(Client);

impl AgentClient {
    pub fn new() -> Result<Self> {
        Self::trusting(Vec::new())
    }

    /// Also trusts these certificate authorities. Only tests have any.
    pub(crate) fn trusting(authorities: Vec<Certificate>) -> Result<Self> {
        // It lacks post-quantum encryption, which protects secrets for the
        // future. Requests hold no key and no password.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        // The updater does the same. The first one to come sets it for all.
        let _ = provider.install_default();
        Client::builder()
            .user_agent(concat!("WPKeep/", env!("CARGO_PKG_VERSION")))
            .https_only(true)
            // A redirect could take a signed request somewhere else.
            .redirect(Policy::none())
            .connect_timeout(CONNECT_LIMIT)
            // A busy server closes a kept connection whenever it likes. A
            // request sent just then is lost, and WPKeep can't tell if it was
            // carried out, so each request gets a connection of its own.
            .pool_max_idle_per_host(0)
            .tls_certs_merge(authorities)
            .build()
            .map(Self)
            .map_err(|_| {
                WpKeepError::harmless(
                    ErrorCode::Unsupported,
                    "WPKeep can't check certificates on this computer.",
                )
            })
    }

    /// Asks once. The caller limits how long it may take.
    pub async fn send(&self, to: &AgentAddress, signer: &dyn Signer, call: &Call) -> Result<Value> {
        self.send_to(to, None, signer, call).await
    }

    /// `version` is for an agent that is being updated, and says which of its
    /// versions should answer.
    pub(crate) async fn send_to(
        &self,
        to: &AgentAddress,
        version: Option<&'static str>,
        signer: &dyn Signer,
        call: &Call,
    ) -> Result<Value> {
        let (received, nonce) = self.ask(to.place(), version, signer, call).await?;
        read(received, to, &nonce)
    }

    /// The answer isn't checked yet. Also returns what it has to be signed for.
    pub(crate) async fn ask(
        &self,
        to: &AgentPlace,
        version: Option<&'static str>,
        signer: &dyn Signer,
        call: &Call,
    ) -> Result<(Received, String)> {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let sent = Sent {
            version,
            ..Sent::new(to, signer, body(call), now).await?
        };
        Ok((self.deliver(to, &sent).await?, sent.nonce))
    }

    pub(crate) async fn deliver(&self, to: &AgentPlace, sent: &Sent) -> Result<Received> {
        let mut request = self
            .0
            .post(to.url.clone())
            .header("Content-Type", "application/json")
            .header("X-WPKeep-Protocol", PROTOCOL)
            .header("X-WPKeep-Agent", to.agent.to_string())
            .header("X-WPKeep-Timestamp", sent.timestamp)
            .header("X-WPKeep-Nonce", &sent.nonce)
            .header("X-WPKeep-Signature", &sent.signature)
            .body(sent.body.clone());
        if let Some(version) = sent.version {
            request = request.header("X-WPKeep-Version", version);
        }
        let answer = request
            .send()
            .await
            .map_err(|error| errors::no_answer(&error))?;
        Received::from(answer).await
    }

    /// Opens an address as a visitor would.
    pub(crate) async fn visit(&self, url: Url) -> Result<Received> {
        let answer = self.0.get(url).send().await;
        Received::from(answer.map_err(|error| errors::no_answer(&error))?).await
    }
}

/// A signed request.
#[derive(Clone)]
pub(crate) struct Sent {
    pub timestamp: i64,
    pub nonce: String,
    pub signature: String,
    pub body: Vec<u8>,
    pub version: Option<&'static str>,
}

impl Sent {
    pub async fn new(
        to: &AgentPlace,
        signer: &dyn Signer,
        body: Vec<u8>,
        timestamp: i64,
    ) -> Result<Self> {
        if signer.algorithm() != SignatureAlgorithm::Ed25519 {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "The agent can't check this kind of signature.",
            ));
        }
        if body.len() > MOST_SENT {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This is too much for one request to the agent.",
            ));
        }
        // From the operating system's random numbers, as every ID.
        let nonce = encode(Uuid::new_v4().as_bytes());
        let text = Request {
            path: to.url.path(),
            agent: to.agent,
            timestamp,
            nonce: &nonce,
            body: &body,
        }
        .text();
        let signature = encode(&signer.sign(text.as_bytes()).await?);
        Ok(Self {
            timestamp,
            nonce,
            signature,
            body,
            version: None,
        })
    }
}

pub(crate) fn body(call: &Call) -> Vec<u8> {
    json!({
        "op": call.operation,
        "version": call.version,
        "runId": call.run,
        "input": call.input,
    })
    .to_string()
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rcgen::{CertificateParams, KeyPair, date_time_ymd};
    use rustls::{ServerConfig, pki_types::PrivateKeyDer};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    use tokio_rustls::TlsAcceptor;

    use super::*;
    use crate::support::{TestSigner, app_key, own_key};

    /// A site that always gives this answer.
    // Post-quantum encryption makes no difference to a pretend site.
    #[allow(deprecated)]
    async fn site(answer: &'static str, expired: bool) -> (String, Certificate) {
        let key = KeyPair::generate().unwrap();
        let mut about = CertificateParams::new(["localhost".to_owned()]).unwrap();
        if expired {
            about.not_after = date_time_ymd(2020, 1, 1);
        }
        let certificate = about.self_signed(&key).unwrap();
        let trusted = Certificate::from_der(certificate.der()).unwrap();
        // It also sets the encryption library that the server needs.
        AgentClient::new().unwrap();
        let config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.der().clone()],
                PrivateKeyDer::Pkcs8(key.serialize_der().into()),
            )
            .unwrap();
        let accept = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                // A client that doesn't trust the certificate hangs up.
                if let Ok(mut stream) = accept.accept(stream).await {
                    let _ = stream.read(&mut [0; 8192]).await;
                    let _ = stream.write_all(answer.as_bytes()).await;
                    // A second request gets no answer.
                    let _ = stream.read(&mut [0; 8192]).await;
                }
            }
        });
        (format!("https://localhost:{port}/agent.php"), trusted)
    }

    async fn ask(client: &AgentClient, url: &str) -> WpKeepError {
        let key = own_key().verifying_key().to_bytes();
        let place = AgentPlace::new(url, AgentId::random()).unwrap();
        let to = AgentAddress::new(place, &key).unwrap();
        let call = Call {
            operation: OperationId::from_static("system.status"),
            version: 1,
            run: RunId::random(),
            input: json!({}),
        };
        client
            .send(&to, &TestSigner(app_key()), &call)
            .await
            .unwrap_err()
    }

    #[tokio::test]
    async fn a_certificate_that_is_not_valid_stops_the_request() {
        let (url, _) = site("", false).await;
        let error = ask(&AgentClient::new().unwrap(), &url).await;
        assert_eq!(error.code, ErrorCode::TlsInvalid, "{error}");

        let (url, trusted) = site("", true).await;
        let client = AgentClient::trusting(vec![trusted]).unwrap();
        let error = ask(&client, &url).await;
        assert_eq!(error.code, ErrorCode::TlsInvalid, "{error}");
        #[cfg(target_os = "linux")]
        assert!(error.message.contains("expired"), "{error}");
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let (url, trusted) = site(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: https://localhost:1/\r\nContent-Length: 0\r\n\r\n",
            false,
        )
        .await;
        let client = AgentClient::trusting(vec![trusted]).unwrap();
        let error = ask(&client, &url).await;
        assert_eq!(error.code, ErrorCode::InvalidResponse);
        assert!(error.message.contains("another address"), "{error}");
    }

    /// A busy server can close a connection just when a request arrives.
    #[tokio::test]
    async fn a_connection_is_not_used_twice() {
        let (url, trusted) = site("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", false).await;
        let client = AgentClient::trusting(vec![trusted]).unwrap();
        for _ in 0..3 {
            assert_eq!(ask(&client, &url).await.code, ErrorCode::InvalidResponse);
        }
    }

    #[tokio::test]
    async fn a_site_that_is_not_there_is_named() {
        let port = {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            listener.local_addr().unwrap().port()
        };
        let client = AgentClient::new().unwrap();
        let error = ask(&client, &format!("https://127.0.0.1:{port}/agent.php")).await;
        assert_eq!(error.code, ErrorCode::ConnectTimeout, "{error}");
    }

    #[test]
    fn only_a_plain_https_address_is_accepted() {
        let new = |url: &str| AgentPlace::new(url, AgentId::random());
        assert!(new("https://example.com/wpkeep-agent-a/agent.php").is_ok());
        for wrong in [
            "http://example.com/agent.php",
            "https://example.com/agent.php?key=1",
            "https://example.com/agent.php#part",
            "https://name:word@example.com/agent.php",
            "example.com/agent.php",
        ] {
            assert_eq!(new(wrong).unwrap_err().code, ErrorCode::InvalidInput);
        }
    }

    #[test]
    fn a_key_that_anyone_could_sign_for_is_refused() {
        for key in [vec![], vec![0; 32], vec![1; 31]] {
            let made = AgentPlace::new("https://example.com/a.php", AgentId::random())
                .and_then(|place| AgentAddress::new(place, &key));
            assert_eq!(made.unwrap_err().code, ErrorCode::InvalidInput);
        }
    }
}
