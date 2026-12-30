//! What WPKeep signs in a request, and what an agent signs in its answer. The
//! agent's side is `agent/src/Signing.php`, and both must agree on
//! `agent/tests/vectors.json`.

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use wpkeep_core::contracts::AgentId;

/// Everything about a request that must not be changed on the way.
pub struct Request<'a> {
    pub path: &'a str,
    pub agent: AgentId,
    /// Seconds since 1970.
    pub timestamp: i64,
    /// Different for every request.
    pub nonce: &'a str,
    pub body: &'a [u8],
}

impl Request<'_> {
    /// Starts with its purpose and has one value on each line. No value can
    /// hold a line break, so no two requests give the same text.
    pub fn text(&self) -> String {
        format!(
            "WPKEEP-REQUEST-V1\nPOST\n{}\n{}\n{}\n{}\n{}",
            self.path,
            self.agent,
            self.timestamp,
            self.nonce,
            hash(self.body)
        )
    }
}

/// What a new key of WPKeep's signs, to prove that WPKeep has it.
pub fn key_text(agent: AgentId, key: &str) -> String {
    format!("WPKEEP-KEY-V1\n{agent}\n{key}")
}

/// Whether this agent gave this answer to this request.
pub fn is_answer(
    key: &VerifyingKey,
    agent: AgentId,
    nonce: &str,
    body: &[u8],
    signature: &str,
) -> bool {
    let text = format!("WPKEEP-ANSWER-V1\n{agent}\n{nonce}\n{}", hash(body));
    BASE64_URL_SAFE_NO_PAD
        .decode(signature)
        .ok()
        .and_then(|bytes| Signature::from_slice(&bytes).ok())
        .is_some_and(|signature| key.verify_strict(text.as_bytes(), &signature).is_ok())
}

pub fn encode(bytes: &[u8]) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hash(body: &[u8]) -> String {
    use std::fmt::Write;

    Sha256::digest(body)
        .iter()
        .fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::Signer;

    use super::*;
    use crate::support::{app_key, own_key, vectors};

    #[test]
    fn requests_are_signed_as_the_agent_expects() {
        let vectors = vectors();
        for one in vectors.requests {
            let request = Request {
                path: &one.path,
                agent: vectors.agent,
                timestamp: one.timestamp,
                nonce: &one.nonce,
                body: one.body.as_bytes(),
            };
            assert_eq!(request.text(), one.text, "{}", one.name);
            let signature = app_key().sign(one.text.as_bytes());
            assert_eq!(encode(&signature.to_bytes()), one.signature, "{}", one.name);
        }
    }

    #[test]
    fn only_the_agents_own_answer_to_this_request_is_accepted() {
        let vectors = vectors();
        let key = own_key().verifying_key();
        for one in vectors.answers {
            let accepts = |key, agent, nonce: &str, body: &str, signature: &str| {
                is_answer(key, agent, nonce, body.as_bytes(), signature)
            };
            let (agent, name) = (vectors.agent, &one.name);
            assert!(
                accepts(&key, agent, &one.nonce, &one.body, &one.signature),
                "{name}"
            );
            let changed = format!("{} ", one.body);
            assert!(
                !accepts(&key, agent, &one.nonce, &changed, &one.signature),
                "{name}"
            );
            assert!(
                !accepts(&key, agent, "another", &one.body, &one.signature),
                "{name}"
            );
            let other = AgentId::random();
            assert!(
                !accepts(&key, other, &one.nonce, &one.body, &one.signature),
                "{name}"
            );
            let app = app_key().verifying_key();
            assert!(
                !accepts(&app, agent, &one.nonce, &one.body, &one.signature),
                "{name}"
            );
            assert!(!accepts(&key, agent, &one.nonce, &one.body, ""), "{name}");
        }
    }
}
