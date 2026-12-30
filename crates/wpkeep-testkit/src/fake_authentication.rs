use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use async_trait::async_trait;
use wpkeep_core::contracts::{
    Authentication, CredentialKind, CredentialRef, CredentialStore, ErrorCode, Lease, Purpose,
    Result, SecretBytes, Signer, SiteId, WpKeepError,
};

type Entry = (SiteId, CredentialKind, String);

/// Keeps credentials in memory, with the real scope rule.
#[derive(Default)]
pub struct FakeAuthentication {
    secrets: Mutex<HashMap<CredentialRef, Entry>>,
    own_key: Mutex<Option<String>>,
}

impl FakeAuthentication {
    /// How many credentials a site has.
    #[must_use]
    pub fn count(&self, site: SiteId) -> usize {
        self.secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|(owner, ..)| *owner == site)
            .count()
    }

    pub fn add(&self, site: SiteId, password: impl Into<String>) -> CredentialRef {
        self.add_kind(site, CredentialKind::Password, password)
    }

    pub fn add_kind(
        &self,
        site: SiteId,
        kind: CredentialKind,
        secret: impl Into<String>,
    ) -> CredentialRef {
        let reference = CredentialRef::random();
        self.secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(reference, (site, kind, secret.into()));
        reference
    }
}

#[async_trait]
impl Authentication for FakeAuthentication {
    async fn signer(&self, _: CredentialRef, _: &Purpose) -> Result<Box<dyn Signer>> {
        Err(WpKeepError::harmless(
            ErrorCode::Unsupported,
            "The fake can't sign.",
        ))
    }

    async fn lease(&self, credential: CredentialRef, purpose: &Purpose) -> Result<Lease> {
        let (kind, secret) = self.check(purpose.site_id, credential)?;
        Ok(Lease {
            kind,
            secret: SecretBytes::new(secret.into_bytes()),
        })
    }
}

impl FakeAuthentication {
    fn check(&self, site: SiteId, credential: CredentialRef) -> Result<(CredentialKind, String)> {
        let secrets = self.secrets.lock().unwrap_or_else(PoisonError::into_inner);
        let (owner, kind, secret) = secrets.get(&credential).ok_or_else(|| {
            WpKeepError::harmless(ErrorCode::CredentialNotFound, "No such credential.")
        })?;
        if *owner == site {
            Ok((*kind, secret.clone()))
        } else {
            Err(WpKeepError::harmless(
                ErrorCode::CredentialScopeMismatch,
                "This credential belongs to another site.",
            ))
        }
    }

    fn put(
        &self,
        site: SiteId,
        credential: CredentialRef,
        kind: CredentialKind,
        secret: &SecretBytes,
    ) {
        let secret = String::from_utf8_lossy(secret.expose()).into_owned();
        self.secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(credential, (site, kind, secret));
    }
}

#[async_trait]
impl CredentialStore for FakeAuthentication {
    async fn add(
        &self,
        site: SiteId,
        kind: CredentialKind,
        secret: SecretBytes,
    ) -> Result<CredentialRef> {
        let credential = CredentialRef::random();
        self.put(site, credential, kind, &secret);
        Ok(credential)
    }

    async fn replace(
        &self,
        site: SiteId,
        credential: CredentialRef,
        kind: CredentialKind,
        secret: SecretBytes,
    ) -> Result<()> {
        self.check(site, credential)?;
        self.put(site, credential, kind, &secret);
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
            .retain(|_, (owner, ..)| *owner != site);
        Ok(())
    }

    async fn own_key(&self) -> Result<Option<SecretBytes>> {
        let key = self.own_key.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(key
            .as_ref()
            .map(|key| SecretBytes::new(key.clone().into_bytes())))
    }

    async fn save_own_key(&self, key: SecretBytes) -> Result<()> {
        let key = String::from_utf8_lossy(key.expose()).into_owned();
        *self.own_key.lock().unwrap_or_else(PoisonError::into_inner) = Some(key);
        Ok(())
    }
}
