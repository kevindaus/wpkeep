//! Gives an agent a newer version of its code, and WPKeep a new key.

use std::{collections::BTreeMap, time::Duration};

use base64::{Engine, prelude::BASE64_STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::time::Instant;
use wpkeep_core::contracts::{Effect, ErrorCode, Result, RunContext, Signer, WpKeepError};

use crate::{
    AgentAddress, AgentClient, AgentRelease,
    pairing::{FoundIdentity, output},
    problem::tidy,
    settings,
    signing::{encode, key_text},
};

/// Firewalls often stop requests above 128 KB, and base64 adds a third.
const PIECE: usize = 45_000;
/// How long WPKeep goes on once the new version is in use, whatever the
/// user's own limit was.
const FINISH_LIMIT: Duration = Duration::from_secs(90);
const TRIES: usize = 3;
const PAUSE: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
struct Status {
    agent_version: String,
}

#[derive(Deserialize)]
struct Offered {
    offered: bool,
}

/// One agent, as asked by one user.
struct Asking<'a> {
    client: &'a AgentClient,
    address: &'a AgentAddress,
    signer: &'a dyn Signer,
}

impl AgentClient {
    /// The version of a paired agent.
    pub async fn version(
        &self,
        settings: &BTreeMap<String, String>,
        signer: &dyn Signer,
        context: &RunContext,
    ) -> Result<String> {
        let address = settings::read(settings)?;
        let agent = Asking {
            client: self,
            address: &address,
            signer,
        };
        agent.version(None, context).await
    }

    /// Replaces the agent's code if the release is newer. The new version is
    /// tried beside the old one first, and the old one comes back if the new
    /// one doesn't answer. Returns whether anything was replaced.
    pub async fn update(
        &self,
        settings: &BTreeMap<String, String>,
        release: &AgentRelease,
        signer: &dyn Signer,
        context: &RunContext,
    ) -> Result<bool> {
        let address = settings::read(settings)?;
        let agent = Asking {
            client: self,
            address: &address,
            signer,
        };
        let old = agent.version(None, context).await?;
        if !release.is_newer_than(&old) {
            return Ok(false);
        }
        if !release.is_current(OffsetDateTime::now_utc().date()) {
            return Err(failed(
                Effect::None,
                "The agent in this copy of WPKeep is too old to be installed. Update WPKeep first.",
            ));
        }

        let new = release.version();
        context.step(format!("Sending version {new} of the agent."));
        agent.send(release, context).await?;
        context.step("Trying the new version beside the old one.");
        if let Err(error) = agent.works(Some("incoming"), new, context).await {
            // The agent deletes it in an hour if this fails.
            let _ = agent.ask(None, "update.finish", json!({}), context).await;
            return Err(if error.code == ErrorCode::Cancelled {
                error
            } else {
                because(
                    &error,
                    Effect::None,
                    "The agent's new version doesn't work on this site, so the old one stays.",
                )
            });
        }

        // The site must not stay half-way when the user cancels now.
        let own = RunContext {
            on_progress: context.on_progress.clone(),
            ..RunContext::new(context.run_id, Instant::now() + FINISH_LIMIT)
        };
        agent.switch(&old, new, &own).await?;
        // If this fails, the agent does it in an hour.
        let _ = agent.ask(None, "update.finish", json!({}), &own).await;
        own.step(format!("The agent has version {new} now."));
        Ok(true)
    }

    /// Makes the agent accept another key of WPKeep's in place of the current
    /// one. The old key ends with the first request that has the new one.
    ///
    /// Save the new key before this, and delete the old one only after this
    /// succeeds. After an error, one of the two still works.
    pub async fn replace_key(
        &self,
        settings: &BTreeMap<String, String>,
        current: &dyn Signer,
        new: &dyn Signer,
        new_public: &[u8; 32],
        context: &RunContext,
    ) -> Result<()> {
        let address = settings::read(settings)?;
        let agent = |signer| Asking {
            client: self,
            address: &address,
            signer,
        };
        let key = encode(new_public);
        let text = key_text(address.place().agent(), &key);
        let proof = encode(&new.sign(text.as_bytes()).await?);
        let input = json!({"newKey": key, "proof": proof});
        context.step("Giving the agent a new key.");
        let answer = agent(current)
            .ask(None, "key.replace", input, context)
            .await?;
        let answer: Offered = output(answer)?;
        if !answer.offered {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "The agent didn't accept the new key.",
            ));
        }
        agent(new)
            .version(None, context)
            .await
            .map(|_| ())
            .map_err(|mut error| {
                error.effect = Effect::Unknown;
                error
            })
    }
}

impl Asking<'_> {
    /// `version` is the one that should answer, or the current one.
    async fn ask(
        &self,
        version: Option<&'static str>,
        operation: &'static str,
        input: Value,
        context: &RunContext,
    ) -> Result<Value> {
        let call = crate::pairing::call(operation, input, context);
        let asking = self
            .client
            .send_to(self.address, version, self.signer, &call);
        context.limit(Effect::None, asking).await
    }

    async fn version(&self, version: Option<&'static str>, context: &RunContext) -> Result<String> {
        let status = self
            .ask(version, "system.status", json!({}), context)
            .await?;
        output::<Status>(status).map(|status| tidy(&status.agent_version))
    }

    async fn send(&self, release: &AgentRelease, context: &RunContext) -> Result<()> {
        let list = json!({"list": release.list(), "signature": release.signature()});
        self.ask(None, "update.begin", list, context).await?;
        let mut pieces = vec![(0, BTreeMap::new())];
        for (name, text) in release.files() {
            if pieces
                .last()
                .is_none_or(|(size, _)| size + text.len() > PIECE)
            {
                pieces.push((0, BTreeMap::new()));
            }
            if let Some((size, files)) = pieces.last_mut() {
                *size += text.len();
                files.insert(name, BASE64_STANDARD.encode(text));
            }
        }
        for (_, files) in pieces {
            let files = json!({ "files": files });
            self.ask(None, "update.files", files, context).await?;
        }
        Ok(())
    }

    /// Whether this version answers, also after it started WordPress.
    async fn works(
        &self,
        version: Option<&'static str>,
        expected: &str,
        context: &RunContext,
    ) -> Result<()> {
        if self.version(version, context).await? != expected {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidResponse,
                "Another version of the agent answered.",
            ));
        }
        let site = self
            .ask(version, "system.identify", json!({}), context)
            .await;
        match site {
            Ok(site) => output::<FoundIdentity>(site)?
                .read(self.address.place().agent())
                .map(|_| ()),
            // The agent works, and tells what is wrong with the site.
            Err(error) if error.code == ErrorCode::WordpressError => Ok(()),
            Err(error) => Err(error),
        }
    }

    async fn switch(&self, old: &str, new: &str, context: &RunContext) -> Result<()> {
        context.step("Switching to the new version.");
        // Its answer can get lost, so what counts is which version answers.
        let switched = self.ask(None, "update.switch", json!({}), context).await;
        let mut problem = None;
        for attempt in 0..TRIES {
            if attempt > 0 {
                tokio::time::sleep(PAUSE).await;
            }
            match self.works(None, new, context).await {
                Ok(()) => return Ok(()),
                Err(error) => problem = Some(error),
            }
            if let Err(error) = &switched
                && self
                    .version(None, context)
                    .await
                    .is_ok_and(|version| version == old)
            {
                return Err(because(
                    error,
                    Effect::None,
                    "The agent couldn't switch to its new version, so the old one stays.",
                ));
            }
        }

        context.step("The new version doesn't answer. Bringing the old one back.");
        for attempt in 0..TRIES {
            if attempt > 0 {
                tokio::time::sleep(PAUSE).await;
            }
            // Its answer can get lost too.
            let _ = self
                .ask(Some("previous"), "update.undo", json!({}), context)
                .await;
            if self
                .version(None, context)
                .await
                .is_ok_and(|version| version == old)
            {
                let text =
                    "The agent's new version didn't work on this site, so the old one is back.";
                return Err(problem.map_or_else(
                    || failed(Effect::None, text),
                    |error| because(&error, Effect::None, text),
                ));
            }
        }
        Err(failed(
            Effect::Unknown,
            "The agent doesn't answer since its update. Remove its folder from the site and add the agent again.",
        ))
    }
}

fn failed(effect: Effect, message: &str) -> WpKeepError {
    WpKeepError::new(ErrorCode::UpdateFailed, effect, message)
}

/// Keeps what an update's error was about.
fn because(error: &WpKeepError, effect: Effect, message: &str) -> WpKeepError {
    failed(effect, &format!("{message} The reason: {}", error.message))
}
