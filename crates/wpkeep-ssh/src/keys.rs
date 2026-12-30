use russh::keys::{Algorithm, PrivateKey, decode_secret_key, key::safe_rng, ssh_key::LineEnding};
use wpkeep_core::contracts::{ErrorCode, Result, SecretBytes, WpKeepError};

const LARGEST_KEY_FILE: usize = 64 * 1024;
const OWN_KEY_NAME: &str = "WPKeep";

/// Reads a key file that the user chose, and returns the key in one format
/// and without its passphrase. WPKeep encrypts it again before storing it.
///
/// Reads OpenSSH, PEM and PuTTY files.
pub fn unlock_key(file: &SecretBytes, passphrase: Option<&SecretBytes>) -> Result<SecretBytes> {
    let text = Some(file.expose())
        .filter(|bytes| bytes.len() <= LARGEST_KEY_FILE)
        .and_then(|bytes| str::from_utf8(bytes).ok())
        .ok_or_else(not_a_key)?;
    if text.trim_start().starts_with("ssh-") || text.contains("PUBLIC KEY") {
        return Err(invalid(
            "This is the public half of a key. Choose the private key file, which usually has no .pub ending.",
        ));
    }
    let passphrase = passphrase
        .map(|passphrase| str::from_utf8(passphrase.expose()).map_err(|_| wrong_passphrase()))
        .transpose()?;
    let locked = is_locked(text);
    let key = match (locked, passphrase) {
        (true, None) => return Err(invalid("This key has a passphrase. Enter it as well.")),
        (true, Some(passphrase)) => {
            decode_secret_key(text, Some(passphrase)).map_err(|_| wrong_passphrase())?
        }
        (false, _) => decode_secret_key(text, None).map_err(|_| not_a_key())?,
    };
    let plain = key.to_openssh(LineEnding::LF).map_err(|_| not_a_key())?;
    Ok(SecretBytes::new(plain.as_bytes().to_vec()))
}

/// Makes WPKeep's own key. Its name helps people to recognize it on a server.
pub fn new_key() -> Result<SecretBytes> {
    let failed = |_| {
        WpKeepError::harmless(
            ErrorCode::CredentialUnreadable,
            "WPKeep couldn't make a key. Save the password instead.",
        )
    };
    let mut key = PrivateKey::random(&mut safe_rng(), Algorithm::Ed25519).map_err(failed)?;
    key.set_comment(OWN_KEY_NAME);
    let text = key.to_openssh(LineEnding::LF).map_err(failed)?;
    Ok(SecretBytes::new(text.as_bytes().to_vec()))
}

/// Reads a key that [`unlock_key`] or [`new_key`] returned.
pub fn stored_key(secret: &[u8]) -> Result<PrivateKey> {
    PrivateKey::from_openssh(secret).map_err(|_| {
        WpKeepError::harmless(
            ErrorCode::CredentialUnreadable,
            "WPKeep can't read the saved key. Choose the key file again.",
        )
    })
}

fn is_locked(text: &str) -> bool {
    if let Some(line) = text.lines().find(|line| line.starts_with("Encryption:")) {
        return line.trim_end() != "Encryption: none";
    }
    text.contains("ENCRYPTED")
        || PrivateKey::from_openssh(text.trim()).is_ok_and(|key| key.is_encrypted())
}

fn wrong_passphrase() -> WpKeepError {
    invalid("The passphrase doesn't open this key.")
}

fn not_a_key() -> WpKeepError {
    invalid("This file isn't a private key that WPKeep can read. Ed25519, RSA and ECDSA keys work.")
}

fn invalid(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, message)
}
