use std::sync::Arc;

use russh::{
    Error, MethodKind, MethodSet,
    client::{AuthResult, Handle, KeyboardInteractiveAuthResponse as Reply},
    keys::{Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg},
};
use wpkeep_core::contracts::{CredentialKind, ErrorCode, Lease, Result, WpKeepError};

use crate::{
    errors::{connection_error, rejected},
    host_key::Gate,
    keys::stored_key,
};

/// Some servers add an empty round after the password.
const MOST_ROUNDS: usize = 4;

const WRONG_PASSWORD: &str = "The server rejected the saved password.";
const SECOND_STEP: &str =
    "This server asks for a second login step, such as a code. WPKeep can't answer that yet.";

/// What WPKeep will show the server. Read before connecting, so that a key
/// that cannot be used never costs a login attempt.
pub enum Login {
    Password(Lease),
    Key(Arc<PrivateKey>),
}

impl Login {
    pub fn read(lease: Lease) -> Result<Self> {
        match lease.kind {
            CredentialKind::Password => Ok(Self::Password(lease)),
            CredentialKind::SshPrivateKey => {
                stored_key(lease.expose()).map(Arc::new).map(Self::Key)
            }
            CredentialKind::KeyPassphrase | CredentialKind::AgentSigningKey => {
                Err(WpKeepError::harmless(
                    ErrorCode::InvalidInput,
                    "SSH needs a password or a private key.",
                ))
            }
        }
    }

    pub const fn name(&self) -> &'static str {
        match self {
            Self::Password(_) => "a password",
            Self::Key(_) => "a key",
        }
    }

    /// Logs in with one attempt. Servers block accounts and addresses that
    /// fail repeatedly, so WPKeep never tries something else instead.
    pub async fn perform(self, connection: &mut Handle<Gate>, user: &str) -> Result<()> {
        match self {
            Self::Password(password) => with_password(connection, user, &password).await,
            Self::Key(key) => with_key(connection, user, key).await,
        }
    }
}

/// For a connection that ends after the login was sent. Many servers refuse a
/// login by hanging up. A lost connection would be tried again, which would
/// repeat a login that may be wrong.
fn ended(_: Error) -> WpKeepError {
    rejected("The connection ended during login. Check the saved login, then test again.")
}

fn before_login(error: Error) -> WpKeepError {
    connection_error(&error)
}

/// What a refusal means. The library also reports a connection that ended as
/// a refusal, but then the server named no methods.
fn refusal(remaining: &MethodSet, one_step_done: bool, message: &str) -> WpKeepError {
    if one_step_done {
        rejected(SECOND_STEP)
    } else if remaining.is_empty() {
        ended(Error::RecvError)
    } else {
        rejected(message)
    }
}

fn check(result: AuthResult, message: &str) -> Result<()> {
    match result {
        AuthResult::Success => Ok(()),
        AuthResult::Failure {
            remaining_methods,
            partial_success,
        } => Err(refusal(&remaining_methods, partial_success, message)),
    }
}

async fn with_key(connection: &mut Handle<Gate>, user: &str, key: Arc<PrivateKey>) -> Result<()> {
    let hash = if matches!(key.algorithm(), Algorithm::Rsa { .. }) {
        match connection
            .best_supported_rsa_hash()
            .await
            .map_err(before_login)?
        {
            Some(None) => {
                return Err(rejected(
                    "This server accepts RSA keys only in a way that is no longer safe. Use an Ed25519 key.",
                ));
            }
            Some(hash) => hash,
            // The server didn't say. The old SHA-1 form is never tried.
            None => Some(HashAlg::Sha512),
        }
    } else {
        None
    };
    let key = PrivateKeyWithHashAlg::new(key, hash);
    let result = connection
        .authenticate_publickey(user, key)
        .await
        .map_err(ended)?;
    check(result, "The server rejected the saved key.")
}

async fn with_password(connection: &mut Handle<Gate>, user: &str, password: &Lease) -> Result<()> {
    let password = str::from_utf8(password.expose())
        .map_err(|_| rejected("The saved password can't be used with SSH. Enter it again."))?;
    // Asking without a login shows which methods the server accepts, and
    // servers do not count it as a failure.
    let accepted = match connection
        .authenticate_none(user)
        .await
        .map_err(before_login)?
    {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure {
            remaining_methods, ..
        } => remaining_methods,
    };
    if accepted.is_empty() {
        Err(before_login(Error::RecvError))
    } else if accepted.contains(&MethodKind::Password) {
        let result = connection
            .authenticate_password(user, password)
            .await
            .map_err(ended)?;
        check(result, WRONG_PASSWORD)
    } else if accepted.contains(&MethodKind::KeyboardInteractive) {
        answer_questions(connection, user, password).await
    } else {
        Err(rejected(
            "This server doesn't accept passwords. Use a private key.",
        ))
    }
}

/// Answers one hidden question with the password. Any other question is
/// something WPKeep must not guess at.
async fn answer_questions(connection: &mut Handle<Gate>, user: &str, password: &str) -> Result<()> {
    let mut reply = connection
        .authenticate_keyboard_interactive_start(user, None::<String>)
        .await
        .map_err(before_login)?;
    let mut answered = false;
    for _ in 0..MOST_ROUNDS {
        let answers = match reply {
            Reply::Success => return Ok(()),
            Reply::Failure {
                remaining_methods,
                partial_success,
            } => {
                return Err(refusal(&remaining_methods, partial_success, WRONG_PASSWORD));
            }
            Reply::InfoRequest { prompts, .. } => match prompts.as_slice() {
                [] => Vec::new(),
                [question] if !answered && !question.echo => {
                    answered = true;
                    vec![password.to_owned()]
                }
                _ => break,
            },
        };
        reply = connection
            .authenticate_keyboard_interactive_respond(answers)
            .await
            .map_err(ended)?;
    }
    Err(rejected(SECOND_STEP))
}
