//! The public test keys, and an agent's address to use them with.

use std::collections::HashMap;

use async_trait::async_trait;
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use ed25519_dalek::{Signer as _, SigningKey};
use serde::Deserialize;
use wpkeep_core::contracts::{
    AgentId, Authentication, CredentialRef, Lease, Purpose, Result, SignatureAlgorithm, Signer,
    SiteId,
};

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

/// Holds signing keys, with the real rule about other sites.
#[derive(Default)]
pub struct TestKeys(pub HashMap<CredentialRef, (SiteId, SigningKey)>);

#[async_trait]
impl Authentication for TestKeys {
    async fn signer(
        &self,
        credential: CredentialRef,
        purpose: &Purpose,
    ) -> Result<Box<dyn Signer>> {
        let (site, key) = &self.0[&credential];
        assert_eq!(*site, purpose.site_id);
        Ok(Box::new(TestSigner(key.clone())))
    }

    async fn lease(&self, _: CredentialRef, _: &Purpose) -> Result<Lease> {
        panic!("the agent adapter never needs to see a key");
    }
}
