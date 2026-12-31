use std::{borrow::Cow, fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! uuid_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            #[must_use]
            pub fn random() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = InvalidId;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(text).map(Self).map_err(|_| InvalidId)
            }
        }
    };
}

uuid_id!(
    /// A registered site. It never changes, even when the site's address does.
    SiteId
);
uuid_id!(
    /// One way of reaching a site.
    ProfileId
);
uuid_id!(
    /// Points at a stored credential without revealing it. Safe to log.
    CredentialRef
);
uuid_id!(
    /// One attempt by the user to do something. Retries keep the same ID, so
    /// it also stops a change from being applied twice.
    RunId
);
uuid_id!(
    /// One attempt to back up a site.
    BackupId
);
uuid_id!(
    /// What one change of a site's files replaced or deleted.
    OldFilesId
);
uuid_id!(
    /// The agent installed on a site.
    AgentId
);

macro_rules! name_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(Cow<'static, str>);

        impl $name {
            /// For names written in the source code.
            ///
            /// # Panics
            /// When the name is not valid. In a constant, this fails the build.
            #[must_use]
            pub const fn from_static(name: &'static str) -> Self {
                assert!(is_valid_name(name.as_bytes()), "invalid name");
                Self(Cow::Borrowed(name))
            }

            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = InvalidId;

            fn try_from(name: String) -> Result<Self, Self::Error> {
                if is_valid_name(name.as_bytes()) {
                    Ok(Self(Cow::Owned(name)))
                } else {
                    Err(InvalidId)
                }
            }
        }

        impl From<$name> for String {
            fn from(name: $name) -> Self {
                name.0.into_owned()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

name_id!(
    /// What to do, such as `plugins.list`.
    OperationId
);
name_id!(
    /// What a site can do, such as `plugins.update`.
    CapabilityId
);
name_id!(
    /// A kind of adapter, such as `ssh`. Left open so that adding an adapter
    /// needs no change here.
    AdapterKind
);

impl AdapterKind {
    pub const SSH: Self = Self::from_static("ssh");
    pub const AGENT: Self = Self::from_static("agent");
    pub const SFTP: Self = Self::from_static("sftp");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a valid identifier")]
pub struct InvalidId;

/// Lowercase words of letters, digits and underscores, joined by dots.
const fn is_valid_name(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > 64 {
        return false;
    }
    let mut at_word_start = true;
    let mut i = 0;
    while i < name.len() {
        match name[i] {
            b'a'..=b'z' => at_word_start = false,
            b'0'..=b'9' | b'_' if !at_word_start => {}
            b'.' if !at_word_start => at_word_start = true,
            _ => return false,
        }
        i += 1;
    }
    !at_word_start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_accept_only_dotted_lowercase_words() {
        for good in ["ssh", "plugins.list", "wp_cli.v2"] {
            assert!(OperationId::try_from(good.to_owned()).is_ok(), "{good}");
        }
        for bad in [
            "", ".", "a.", ".a", "a..b", "A", "a b", "a;b", "a/b", "1a", "é",
        ] {
            assert!(OperationId::try_from(bad.to_owned()).is_err(), "{bad}");
        }
        assert!(OperationId::try_from("a".repeat(65)).is_err());
    }

    #[test]
    fn a_stored_name_is_checked_when_read_back() {
        assert!(serde_json::from_str::<OperationId>("\"plugins.list\"").is_ok());
        assert!(serde_json::from_str::<OperationId>("\"rm -rf\"").is_err());
    }
}
