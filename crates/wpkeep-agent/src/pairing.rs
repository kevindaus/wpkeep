//! Gets to know a new agent, and says goodbye to an old one.

use std::collections::BTreeMap;

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use wpkeep_core::contracts::{
    AgentId, Effect, ErrorCode, IdentityStrength, InstallationIdentity, OperationId, Result,
    RunContext, Signer, WpKeepError,
};

use crate::{
    AgentAddress, AgentClient, AgentPlace, Call,
    adapter::unreadable,
    answer::{Received, not_the_agent, read},
    problem::tidy,
    settings,
};

/// What visitors must not see, and a word that each of them holds.
const PRIVATE: [(&str, &str); 5] = [
    ("config.php", "appKey"),
    ("state/keys.php", "secretKey"),
    ("state/agent-log.php", "pair.begin"),
    ("state/rate.php", "__halt_compiler"),
    ("src/Agent.php", "namespace"),
];

/// The site that a new agent is on. The user decides whether it is the right
/// one.
#[derive(Clone, Debug)]
pub struct PairedSite {
    pub identity: InstallationIdentity,
    pub name: String,
    pub wordpress_version: String,
    pub php_version: String,
    pub agent_version: String,
    /// For the connection profile.
    pub settings: BTreeMap<String, String>,
}

/// A site can put anything here.
#[derive(Deserialize)]
pub struct FoundIdentity {
    home_url: String,
    database_hash: Option<String>,
}

#[derive(Deserialize)]
struct Found {
    #[serde(flatten)]
    identity: FoundIdentity,
    name: String,
    wordpress_version: String,
    php_version: String,
    agent_version: String,
}

#[derive(Deserialize)]
struct Confirmed {
    paired: bool,
}

#[derive(Deserialize)]
struct Removed {
    gone: bool,
}

impl FoundIdentity {
    pub fn read(self, agent: AgentId) -> Result<InstallationIdentity> {
        let Self {
            home_url,
            database_hash,
        } = self;
        let is_address = (home_url.starts_with("http://") || home_url.starts_with("https://"))
            && home_url.len() <= 2000
            && !home_url.chars().any(char::is_control);
        let is_hash = |hash: &String| {
            hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        };
        if !is_address || !database_hash.as_ref().is_none_or(is_hash) {
            return Err(unreadable());
        }
        Ok(InstallationIdentity {
            home_url,
            database_hash,
            agent_id: Some(agent),
            strength: IdentityStrength::Verified,
        })
    }
}

impl AgentClient {
    /// Asks a new agent which site it is on. The agent makes its own key now,
    /// and WPKeep takes it on trust: only HTTPS says that this is the site.
    /// Nothing is paired before [`Self::confirm_pairing`].
    pub async fn begin_pairing(
        &self,
        place: &AgentPlace,
        signer: &dyn Signer,
        context: &RunContext,
    ) -> Result<PairedSite> {
        context.step(format!("Asking the new agent at {}.", place.host()));
        let call = call("pair.begin", json!({}), context);
        let asking = self.ask(place, None, signer, &call);
        let (received, nonce) = context.limit(Effect::None, asking).await?;
        let key = received
            .header("x-wpkeep-key")
            .and_then(|key| BASE64_URL_SAFE_NO_PAD.decode(key).ok())
            .ok_or_else(|| nobody_new(&received))?;
        let address = AgentAddress::new(place.clone(), &key)?;
        let found: Found = output(read(received, &address, &nonce)?)?;
        context.step(format!(
            "The agent answers. It has version {} and runs with PHP {}.",
            tidy(&found.agent_version),
            tidy(&found.php_version)
        ));
        Ok(PairedSite {
            identity: found.identity.read(place.agent())?,
            name: tidy(&found.name),
            wordpress_version: tidy(&found.wordpress_version),
            php_version: tidy(&found.php_version),
            agent_version: tidy(&found.agent_version),
            settings: settings::write(&address),
        })
    }

    /// Makes sure that visitors can't read the agent's files, and then tells
    /// the agent that the user agreed. Safe to repeat.
    pub async fn confirm_pairing(
        &self,
        settings: &BTreeMap<String, String>,
        signer: &dyn Signer,
        context: &RunContext,
    ) -> Result<()> {
        let address = settings::read(settings)?;
        context.step("Checking that nobody else can open the agent's files.");
        context
            .limit(Effect::None, self.check_private_files(address.place()))
            .await?;
        let confirmed: Confirmed = self.tell(&address, "pair.confirm", signer, context).await?;
        if confirmed.paired {
            context.step("The agent is paired.");
            Ok(())
        } else {
            Err(WpKeepError::harmless(
                ErrorCode::NotGranted,
                "The agent forgot this pairing. Start again.",
            ))
        }
    }

    /// Tells the agent that the user agreed to the site's new address or
    /// database. Returns what the agent goes by from now on, which has to be
    /// what the user saw.
    pub async fn accept_site(
        &self,
        settings: &BTreeMap<String, String>,
        signer: &dyn Signer,
        context: &RunContext,
    ) -> Result<InstallationIdentity> {
        let address = settings::read(settings)?;
        let found: Found = self.tell(&address, "pair.rebind", signer, context).await?;
        found.identity.read(address.place().agent())
    }

    /// Ends the agent's trust in this computer, and lets it delete itself.
    /// From then on it refuses everything. Answers whether all of its files
    /// are gone.
    pub async fn revoke(
        &self,
        settings: &BTreeMap<String, String>,
        signer: &dyn Signer,
        context: &RunContext,
    ) -> Result<bool> {
        let address = settings::read(settings)?;
        let removed: Removed = self
            .tell(&address, "agent.revoke", signer, context)
            .await
            .map_err(|mut error| {
                if error.code.is_transient() || error.code == ErrorCode::Cancelled {
                    error.effect = Effect::Unknown;
                }
                error
            })?;
        Ok(removed.gone)
    }

    /// Whether something still answers at the agent's address.
    pub async fn is_gone(&self, place: &AgentPlace, context: &RunContext) -> Result<bool> {
        let visiting = self.visit(place.url().clone());
        let received = context.limit(Effect::None, visiting).await?;
        match received.status.as_u16() {
            404 | 410 => Ok(true),
            401 => Ok(false),
            _ => Err(not_the_agent(&received, time::OffsetDateTime::now_utc())),
        }
    }

    async fn check_private_files(&self, place: &AgentPlace) -> Result<()> {
        for (file, word) in PRIVATE {
            let Ok(url) = place.url().join(file) else {
                continue;
            };
            let received = self.visit(url).await?;
            let body = String::from_utf8_lossy(&received.body);
            if body.contains(word) || body.contains(&place.agent().to_string()) {
                return Err(WpKeepError::harmless(
                    ErrorCode::PermissionDenied,
                    format!(
                        "Anyone can open the agent's file {file} on this site, so WPKeep doesn't use it. The web server has to run PHP files instead of showing them."
                    ),
                ));
            }
        }
        Ok(())
    }

    async fn tell<T: DeserializeOwned>(
        &self,
        address: &AgentAddress,
        operation: &'static str,
        signer: &dyn Signer,
        context: &RunContext,
    ) -> Result<T> {
        let call = call(operation, json!({}), context);
        let sending = self.send(address, signer, &call);
        output(context.limit(Effect::Unknown, sending).await?)
    }
}

pub(crate) fn call(operation: &'static str, input: Value, context: &RunContext) -> Call {
    Call {
        operation: OperationId::from_static(operation),
        version: 1,
        run: context.run_id,
        input,
    }
}

pub(crate) fn output<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| unreadable())
}

/// Without a key in the answer, this is no agent that waits for WPKeep.
fn nobody_new(received: &Received) -> WpKeepError {
    if received.header("x-wpkeep-signature").is_some() {
        return WpKeepError::harmless(
            ErrorCode::NotGranted,
            "This agent is paired already. Remove it from the site and add a new one.",
        );
    }
    let mut error = not_the_agent(received, time::OffsetDateTime::now_utc());
    if error.code == ErrorCode::RequestRejected {
        "The agent on the site isn't the one that WPKeep made last, or it is more than a day old. Add a new one."
            .clone_into(&mut error.message);
    }
    error
}
