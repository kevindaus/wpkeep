//! A thin layer over XChaCha20-Poly1305. Its random nonces are long enough
//! that no counter is needed.

use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, Generate, Key, KeyInit, Payload},
};
use wpkeep_core::contracts::SecretBytes;
use zeroize::Zeroize;

pub(crate) const KEY_LENGTH: usize = 32;

pub(crate) struct Encrypted {
    pub nonce: Vec<u8>,
    pub value: Vec<u8>,
}

/// The key is unusable, or the data was changed, moved or made with another key.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unreadable;

pub(crate) fn random_key() -> SecretBytes {
    let mut key = Key::<XChaCha20Poly1305>::generate();
    let secret = SecretBytes::new(key.to_vec());
    key.as_mut_slice().zeroize();
    secret
}

/// `context` is not hidden. Decryption works only when it is given again.
pub(crate) fn encrypt(
    key: &SecretBytes,
    context: &str,
    secret: &[u8],
) -> Result<Encrypted, Unreadable> {
    let nonce = XNonce::generate();
    let payload = Payload {
        msg: secret,
        aad: context.as_bytes(),
    };
    Ok(Encrypted {
        value: cipher(key)?
            .encrypt(&nonce, payload)
            .map_err(|_| Unreadable)?,
        nonce: nonce.to_vec(),
    })
}

pub(crate) fn decrypt(
    key: &SecretBytes,
    context: &str,
    encrypted: &Encrypted,
) -> Result<SecretBytes, Unreadable> {
    let nonce = XNonce::try_from(encrypted.nonce.as_slice()).map_err(|_| Unreadable)?;
    let payload = Payload {
        msg: &encrypted.value,
        aad: context.as_bytes(),
    };
    cipher(key)?
        .decrypt(&nonce, payload)
        .map(SecretBytes::new)
        .map_err(|_| Unreadable)
}

fn cipher(key: &SecretBytes) -> Result<XChaCha20Poly1305, Unreadable> {
    XChaCha20Poly1305::new_from_slice(key.expose()).map_err(|_| Unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_key_context_and_data_can_be_read() {
        let key = random_key();
        let encrypted = encrypt(&key, "here", b"secret").unwrap();
        assert_eq!(
            decrypt(&key, "here", &encrypted).unwrap().expose(),
            b"secret"
        );

        assert_eq!(
            decrypt(&key, "elsewhere", &encrypted).err(),
            Some(Unreadable)
        );
        assert_eq!(
            decrypt(&random_key(), "here", &encrypted).err(),
            Some(Unreadable)
        );
        let mut changed = encrypted;
        changed.value[0] ^= 1;
        assert_eq!(decrypt(&key, "here", &changed).err(), Some(Unreadable));
    }

    #[test]
    fn the_same_secret_never_looks_the_same_twice() {
        let key = random_key();
        let first = encrypt(&key, "here", b"secret").unwrap();
        let second = encrypt(&key, "here", b"secret").unwrap();
        assert_ne!(first.nonce, second.nonce);
        assert_ne!(first.value, second.value);
        assert_eq!(random_key().expose().len(), KEY_LENGTH);
    }
}
