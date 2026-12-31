use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What went wrong. Every adapter uses the same codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    ConnectTimeout,
    ConnectionLost,
    DnsFailed,
    OperationTimedOut,

    /// The user has not accepted this server's key yet.
    HostKeyUnknown,
    HostKeyChanged,
    TlsInvalid,
    IdentityMismatch,

    AuthRejected,
    RequestRejected,
    ClockSkew,

    VaultLocked,
    VaultUnavailable,
    CredentialNotFound,
    CredentialScopeMismatch,
    CredentialUnreadable,

    PermissionDenied,
    NotGranted,
    PolicyBlocked,
    ConfirmationRequired,

    Unsupported,
    NoAdapter,
    AgentIncompatible,

    InvalidInput,
    PathOutsideRoot,

    WordpressError,
    WpCliFailed,
    FilesystemError,
    /// The file isn't the one that the user saw, or its name is taken.
    FileChanged,
    InvalidResponse,
    RateLimited,

    PartialFailure,
    OutcomeUnknown,
    Cancelled,

    StorageFailed,
    UpdateFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    Network,
    Trust,
    Authentication,
    Credential,
    Permission,
    Capability,
    Input,
    Remote,
    Outcome,
    /// WPKeep's own data on this computer.
    Local,
}

impl ErrorCode {
    #[must_use]
    pub const fn category(self) -> ErrorCategory {
        match self {
            Self::ConnectTimeout
            | Self::ConnectionLost
            | Self::DnsFailed
            | Self::OperationTimedOut => ErrorCategory::Network,
            Self::HostKeyUnknown
            | Self::HostKeyChanged
            | Self::TlsInvalid
            | Self::IdentityMismatch => ErrorCategory::Trust,
            Self::AuthRejected | Self::RequestRejected | Self::ClockSkew => {
                ErrorCategory::Authentication
            }
            Self::VaultLocked
            | Self::VaultUnavailable
            | Self::CredentialNotFound
            | Self::CredentialScopeMismatch
            | Self::CredentialUnreadable => ErrorCategory::Credential,
            Self::PermissionDenied
            | Self::NotGranted
            | Self::PolicyBlocked
            | Self::ConfirmationRequired => ErrorCategory::Permission,
            Self::Unsupported | Self::NoAdapter | Self::AgentIncompatible => {
                ErrorCategory::Capability
            }
            Self::InvalidInput | Self::PathOutsideRoot => ErrorCategory::Input,
            Self::WordpressError
            | Self::WpCliFailed
            | Self::FilesystemError
            | Self::FileChanged
            | Self::InvalidResponse
            | Self::RateLimited => ErrorCategory::Remote,
            Self::PartialFailure | Self::OutcomeUnknown | Self::Cancelled => ErrorCategory::Outcome,
            Self::StorageFailed | Self::UpdateFailed => ErrorCategory::Local,
        }
    }

    /// Whether the same request could work later with nothing else changed.
    ///
    /// This alone never allows a retry. See [`WpKeepError::may_try_again`].
    #[must_use]
    pub const fn is_transient(self) -> bool {
        matches!(self.category(), ErrorCategory::Network) || matches!(self, Self::RateLimited)
    }
}

/// What a failed attempt may have changed on the site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    None,
    Partial,
    Complete,
    Unknown,
}

/// Something the user can do about an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum UserAction {
    UpdateCredentials,
    ConfirmHostKey,
    ConfirmIdentity,
    UnlockVault,
    UpdateAgent,
    ChangePolicy,
}

/// The only extra details an error may carry. A closed list keeps secrets and
/// raw server output out of logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticKey {
    ExitCode,
    HttpStatus,
    AdapterVersion,
    WordpressVersion,
    PhpVersion,
    RetryAfterSeconds,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct WpKeepError {
    pub code: ErrorCode,
    pub effect: Effect,
    /// Written for the user. It must never contain a secret or raw output.
    pub message: String,
    pub action: Option<UserAction>,
    pub diagnostics: BTreeMap<DiagnosticKey, String>,
}

impl WpKeepError {
    /// An error from before anything was changed on the site.
    #[must_use]
    pub fn harmless(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::new(code, Effect::None, message)
    }

    #[must_use]
    pub fn new(code: ErrorCode, effect: Effect, message: impl Into<String>) -> Self {
        Self {
            code,
            effect,
            message: message.into(),
            action: None,
            diagnostics: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn with_action(mut self, action: UserAction) -> Self {
        self.action = Some(action);
        self
    }

    #[must_use]
    pub fn with_diagnostic(mut self, key: DiagnosticKey, value: impl Into<String>) -> Self {
        self.diagnostics.insert(key, value.into());
        self
    }

    /// Whether another automatic attempt is allowed. The failure must be one
    /// that can pass, and a repeat must not be able to apply a change twice.
    #[must_use]
    pub fn may_try_again(&self, safe_to_repeat: bool) -> bool {
        self.code.is_transient() && (self.effect == Effect::None || safe_to_repeat)
    }
}

pub type Result<T, E = WpKeepError> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeat_needs_a_passing_failure_and_no_risk_of_applying_twice() {
        let lost = |effect| WpKeepError::new(ErrorCode::ConnectionLost, effect, "lost");
        assert!(lost(Effect::None).may_try_again(false));
        assert!(!lost(Effect::Unknown).may_try_again(false));
        assert!(!lost(Effect::Partial).may_try_again(false));
        assert!(lost(Effect::Unknown).may_try_again(true));

        for code in [
            ErrorCode::AuthRejected,
            ErrorCode::HostKeyUnknown,
            ErrorCode::HostKeyChanged,
            ErrorCode::IdentityMismatch,
            ErrorCode::OutcomeUnknown,
        ] {
            assert!(!WpKeepError::harmless(code, "no").may_try_again(true));
        }
    }

    #[test]
    fn codes_are_written_as_the_specification_names_them() {
        let text = serde_json::to_string(&ErrorCode::HostKeyChanged).unwrap();
        assert_eq!(text, "\"HOST_KEY_CHANGED\"");
        let text = serde_json::to_string(&ErrorCode::WpCliFailed).unwrap();
        assert_eq!(text, "\"WP_CLI_FAILED\"");
    }
}
