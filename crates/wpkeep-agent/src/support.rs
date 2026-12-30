//! The public test keys, and an agent's address to use them with.

use async_trait::async_trait;
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use ed25519_dalek::{Signer as _, SigningKey};
use serde::Deserialize;
use wpkeep_core::contracts::{AgentId, Result, SignatureAlgorithm, Signer};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vectors {
    pub agent: AgentId,
    app_seed: String,
    agent_seed: String,
    pub requests: Vec<RequestVector>,
    pub answers: Vec<AnswerVector>,
}

#[derive(Deserialize)]
pub struct RequestVector {
    pub name: String,
    pub path: String,
    pub timestamp: i64,
    pub nonce: String,
    pub body: String,
    pub text: String,
    pub signature: String,
}

#[derive(Deserialize)]
pub struct AnswerVector {
    pub name: String,
    pub nonce: String,
    pub body: String,
    pub signature: String,
}

pub fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../../agent/tests/vectors.json")).unwrap()
}

pub fn app_key() -> SigningKey {
    key(&vectors().app_seed)
}

pub fn own_key() -> SigningKey {
    key(&vectors().agent_seed)
}

fn key(seed: &str) -> SigningKey {
    let seed = BASE64_URL_SAFE_NO_PAD.decode(seed).unwrap();
    SigningKey::try_from(seed.as_slice()).unwrap()
}

pub struct TestSigner(pub SigningKey);

#[async_trait]
impl Signer for TestSigner {
    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::Ed25519
    }

    async fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        Ok(self.0.sign(message).to_bytes().to_vec())
    }
}
