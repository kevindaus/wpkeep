use russh::Error;
use wpkeep_core::contracts::{ErrorCode, UserAction, WpKeepError};

/// Why a connection ended: WPKeep refused the server, or the library failed.
#[derive(Debug)]
pub enum Stop {
    Refused(WpKeepError),
    Library(Error),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Library(error)
    }
}

impl Stop {
    pub fn report(self) -> WpKeepError {
        match self {
            Self::Refused(error) => error,
            Self::Library(error) => connection_error(&error),
        }
    }
}

/// The library's text is never passed on, because it can repeat what the
/// server sent.
pub fn connection_error(error: &Error) -> WpKeepError {
    match error {
        Error::NoCommonAlgo { kind, .. } => {
            tracing::info!(?kind, "the server offers no encryption that WPKeep allows");
            WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This server only offers encryption that is no longer safe. Its host must update it.",
            )
        }
        _ => WpKeepError::harmless(ErrorCode::ConnectionLost, "The connection was lost."),
    }
}

pub fn rejected(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::AuthRejected, message)
        .with_action(UserAction::UpdateCredentials)
}
