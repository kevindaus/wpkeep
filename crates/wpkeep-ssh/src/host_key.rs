use std::{borrow::Cow, sync::Arc};

use russh::{
    client,
    keys::{Algorithm, EcdsaCurve, HashAlg, PublicKey, PublicKeyOrCertificate},
};
use wpkeep_core::{
    connections::HostKeys,
    contracts::{ErrorCode, HostKey, Result, ServerAddress, WpKeepError},
};

use crate::errors::Stop;

const ALGORITHMS: &[Algorithm] = &[
    Algorithm::Ed25519,
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP256,
    },
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP384,
    },
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP521,
    },
    Algorithm::Rsa {
        hash: Some(HashAlg::Sha512),
    },
    Algorithm::Rsa {
        hash: Some(HashAlg::Sha256),
    },
];

/// The kinds of host key to ask for. A server can have several, so WPKeep asks
/// for the kind it knows. Otherwise another kind would look like a change.
pub fn algorithms(trusted: Option<&HostKey>) -> Cow<'static, [Algorithm]> {
    let Some(trusted) = trusted else {
        return Cow::Borrowed(ALGORITHMS);
    };
    let same_kind: Vec<_> = ALGORITHMS
        .iter()
        .filter(|algorithm| kind(algorithm) == trusted.algorithm)
        .cloned()
        .collect();
    if same_kind.is_empty() {
        Cow::Borrowed(ALGORITHMS)
    } else {
        Cow::Owned(same_kind)
    }
}

/// The name of the key itself. RSA has one, whatever the signature uses.
fn kind(algorithm: &Algorithm) -> String {
    match algorithm {
        Algorithm::Rsa { .. } => "ssh-rsa".to_owned(),
        other => other.as_str().to_owned(),
    }
}

fn describe(key: &PublicKey) -> Result<HostKey> {
    Ok(HostKey {
        algorithm: kind(&key.algorithm()),
        key: key.to_bytes().map_err(|_| unusable())?,
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
    })
}

fn unusable() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::Unsupported,
        "This server identifies itself in a way that WPKeep can't check.",
    )
}

/// Answers the library's questions during a connection.
pub struct Gate {
    pub server: ServerAddress,
    pub host_keys: Arc<HostKeys>,
}

impl client::Handler for Gate {
    type Error = Stop;

    /// Runs before any login. Later key changes on the same connection must
    /// show the same key, which the library checks by default.
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Stop> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            // WPKeep never asks for certificates.
            return Err(Stop::Refused(unusable()));
        };
        let key = describe(key).map_err(Stop::Refused)?;
        self.host_keys
            .check(&self.server, key)
            .await
            .map_err(Stop::Refused)?;
        Ok(true)
    }
}
