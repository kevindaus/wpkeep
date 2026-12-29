#![allow(clippy::unwrap_used)]

#[allow(dead_code)]
mod support;

use russh::keys::PrivateKey;
use support::{key, key_file};
use wpkeep_core::contracts::{ErrorCode, SecretBytes};
use wpkeep_ssh::unlock_key;
use wpkeep_testkit::SECRET_MARKER;

fn passphrase() -> SecretBytes {
    SecretBytes::new(format!("{SECRET_MARKER}-passphrase").into_bytes())
}

fn read(name: &str, passphrase: Option<&SecretBytes>) -> PrivateKey {
    let key = unlock_key(&key_file(name), passphrase).unwrap();
    let key = PrivateKey::from_openssh(key.expose()).unwrap();
    assert!(!key.is_encrypted());
    key
}

#[test]
fn keys_from_every_common_program_can_be_read() {
    for name in ["ed25519", "ecdsa", "rsa", "rsa_pem"] {
        read(name, None);
        // An unneeded passphrase does no harm.
        read(name, Some(&passphrase()));
    }
    let same = key("ed25519");
    for (name, passphrase) in [
        ("ed25519.ppk", None),
        ("ed25519_locked.ppk", Some(passphrase())),
    ] {
        let found = read(name, passphrase.as_ref());
        assert_eq!(found.public_key().key_data(), same.public_key().key_data());
    }
    read("ed25519_locked", Some(&passphrase()));
    let pem = read("rsa_pem", None);
    for name in ["rsa_pem_locked", "rsa_pkcs8_locked"] {
        let found = read(name, Some(&passphrase()));
        assert_eq!(found.public_key().key_data(), pem.public_key().key_data());
    }
}

#[test]
fn a_locked_key_needs_its_own_passphrase() {
    let wrong = SecretBytes::new(format!("{SECRET_MARKER}-wrong").into_bytes());
    for name in [
        "ed25519_locked",
        "ed25519_locked.ppk",
        "rsa_pem_locked",
        "rsa_pkcs8_locked",
    ] {
        let error = unlock_key(&key_file(name), None).unwrap_err();
        assert!(error.message.contains("has a passphrase"), "{name}");
        let error = unlock_key(&key_file(name), Some(&wrong)).unwrap_err();
        assert!(error.message.contains("doesn't open"), "{name}");
        assert!(!format!("{error:?}").contains(SECRET_MARKER));
    }
}

#[test]
fn windows_line_endings_do_no_harm() {
    let windows = |name| {
        let text = String::from_utf8(key_file(name).expose().to_vec()).unwrap();
        SecretBytes::new(text.replace('\n', "\r\n").into_bytes())
    };
    for name in ["ed25519", "ed25519.ppk", "rsa_pem"] {
        unlock_key(&windows(name), None).unwrap();
    }
    for name in [
        "ed25519_locked",
        "ed25519_locked.ppk",
        "rsa_pem_locked",
        "rsa_pkcs8_locked",
    ] {
        let error = unlock_key(&windows(name), None).unwrap_err();
        assert!(error.message.contains("has a passphrase"), "{name}");
        unlock_key(&windows(name), Some(&passphrase())).unwrap();
    }
}

#[test]
fn other_files_are_refused() {
    let huge = vec![b'a'; 1024 * 1024];
    for file in [&b""[..], b"hello", b"\xff\xfe", &huge] {
        let error = unlock_key(&SecretBytes::new(file.to_vec()), None).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
    }
    let error = unlock_key(&key_file("ed25519.pub"), None).unwrap_err();
    assert!(error.message.contains("public half"));
}
