use std::fmt;

use async_trait::async_trait;

use super::{ErrorCode, Result, WpKeepError};

/// Where an SSH server answers. Every site on the same server shares it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerAddress {
    host: String,
    port: u16,
}

impl ServerAddress {
    /// Accepts a name or an IP address, and nothing that could mean more.
    pub fn new(host: &str, port: u16) -> Result<Self> {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':');
        if host.is_empty() || host.len() > 253 || host.starts_with('-') || !host.chars().all(plain)
        {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "Enter the server's name or IP address only, such as ssh.example.com.",
            ));
        }
        if port == 0 {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "The port must be between 1 and 65535.",
            ));
        }
        Ok(Self { host, port })
    }

    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }
}

impl fmt::Display for ServerAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} port {}", self.host, self.port)
    }
}

/// The public key by which an SSH server is recognized. It is not a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKey {
    /// For example, `ssh-ed25519`.
    pub algorithm: String,
    pub key: Vec<u8>,
    /// What people compare, such as `SHA256:...`.
    pub fingerprint: String,
}

/// Remembers the server keys that the user accepted.
#[async_trait]
pub trait HostKeyStore: Send + Sync {
    async fn trusted_key(&self, server: &ServerAddress) -> Result<Option<HostKey>>;

    /// Replaces the key accepted earlier for the same server.
    async fn trust_key(&self, server: &ServerAddress, key: &HostKey) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_a_plain_name_or_number() {
        for good in ["example.com", "192.0.2.7", "2001:db8::1", " Example.COM. "] {
            assert!(ServerAddress::new(good, 22).is_ok(), "{good}");
        }
        for bad in [
            "",
            "-oProxyCommand=x",
            "a b",
            "user@host",
            "a/b",
            "a\0b",
            "[::1]",
        ] {
            assert!(ServerAddress::new(bad, 22).is_err(), "{bad}");
        }
        assert!(ServerAddress::new("example.com", 0).is_err());
        assert_eq!(
            ServerAddress::new("EXAMPLE.com.", 22),
            ServerAddress::new("example.com", 22)
        );
    }
}
