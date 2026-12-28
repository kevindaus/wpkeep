use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use async_trait::async_trait;
use wpkeep_core::contracts::{
    Authentication, CredentialRef, ErrorCode, Purpose, Result, SecretBytes, Signer, SiteId,
    WpKeepError,
};

/// Hands out passwords that a test registered, with the real scope rule.
#[derive(Default)]
pub struct FakeAuthentication {
    secrets: Mutex<HashMap<CredentialRef, (SiteId, String)>>,
}

impl FakeAuthentication {
    pub fn add(&self, site: SiteId, secret: impl Into<String>) -> CredentialRef {
        let reference = CredentialRef::random();
        self.secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(reference, (site, secret.into()));
        reference
    }
}

#[async_trait]
impl Authentication for FakeAuthentication {
    async fn signer(&self, _: CredentialRef, _: &Purpose) -> Result<Box<dyn Signer>> {
        Err(WpKeepError::harmless(
            ErrorCode::Unsupported,
            "The fake holds passwords only.",
        ))
    }

    async fn lease(&self, credential: CredentialRef, purpose: &Purpose) -> Result<SecretBytes> {
        let secrets = self.secrets.lock().unwrap_or_else(PoisonError::into_inner);
        let (site, secret) = secrets.get(&credential).ok_or_else(|| {
            WpKeepError::harmless(ErrorCode::CredentialNotFound, "No such credential.")
        })?;
        if *site != purpose.site_id {
            return Err(WpKeepError::harmless(
                ErrorCode::CredentialScopeMismatch,
                "This credential belongs to another site.",
            ));
        }
        Ok(SecretBytes::new(secret.clone().into_bytes()))
    }
}
