use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use async_trait::async_trait;
use wpkeep_core::contracts::{
    Authentication, CredentialKind, CredentialRef, CredentialStore, ErrorCode, Purpose, Result,
    SecretBytes, Signer, SiteId, WpKeepError,
};

/// Keeps passwords in memory, with the real scope rule.
#[derive(Default)]
pub struct FakeAuthentication {
    secrets: Mutex<HashMap<CredentialRef, (SiteId, String)>>,
}

impl FakeAuthentication {
    /// How many credentials a site has.
    #[must_use]
    pub fn count(&self, site: SiteId) -> usize {
        self.secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|(owner, _)| *owner == site)
            .count()
    }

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
        self.check(purpose.site_id, credential)
            .map(|secret| SecretBytes::new(secret.into_bytes()))
    }
}

impl FakeAuthentication {
    fn check(&self, site: SiteId, credential: CredentialRef) -> Result<String> {
        let secrets = self.secrets.lock().unwrap_or_else(PoisonError::into_inner);
        let (owner, secret) = secrets.get(&credential).ok_or_else(|| {
            WpKeepError::harmless(ErrorCode::CredentialNotFound, "No such credential.")
        })?;
        if *owner == site {
            Ok(secret.clone())
        } else {
            Err(WpKeepError::harmless(
                ErrorCode::CredentialScopeMismatch,
                "This credential belongs to another site.",
            ))
        }
    }

    fn put(&self, site: SiteId, credential: CredentialRef, secret: &SecretBytes) {
        let secret = String::from_utf8_lossy(secret.expose()).into_owned();
        self.secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(credential, (site, secret));
    }
}

#[async_trait]
impl CredentialStore for FakeAuthentication {
    async fn add(
        &self,
        site: SiteId,
        _: CredentialKind,
        secret: SecretBytes,
    ) -> Result<CredentialRef> {
        let credential = CredentialRef::random();
        self.put(site, credential, &secret);
        Ok(credential)
    }

    async fn replace(
        &self,
        site: SiteId,
        credential: CredentialRef,
        _: CredentialKind,
        secret: SecretBytes,
    ) -> Result<()> {
        self.check(site, credential)?;
        self.put(site, credential, &secret);
        Ok(())
    }

    async fn remove(&self, site: SiteId, credential: CredentialRef) -> Result<()> {
        self.check(site, credential)?;
        self.secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&credential);
        Ok(())
    }

    async fn remove_site(&self, site: SiteId) -> Result<()> {
        self.secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, (owner, _)| *owner != site);
        Ok(())
    }
}
