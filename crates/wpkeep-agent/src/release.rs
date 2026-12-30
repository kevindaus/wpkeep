//! Signed versions of the agent's own code. The agent's side is
//! `agent/src/Release.php`.

use std::{collections::BTreeMap, fmt::Write};

use base64::{
    Engine,
    prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD},
};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use time::Date;
use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};

use crate::{bundle::CODE, signing::hash};

/// What `ssh-keygen -Y sign` gets as its `-n`, so that no other signature by
/// the same key counts.
pub const PURPOSE: &str = "wpkeep-agent-release";
const PRODUCT: &str = "wpkeep-agent";
const OLDEST_PHP: &str = "7.4";
const LIST: &str = include_str!("../../../agent/release/list.json");
const SIGNATURE: &str = include_str!("../../../agent/release/list.json.sig");
const KEYS_FILE: &str = "src/ReleaseKeys.php";
/// Its place on a site is the loader's, which no update changes.
const ENTRY: &str = "agent.php";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct List {
    product: String,
    version: String,
    min_php: String,
    /// The last day on which an agent accepts it.
    expires: String,
    files: BTreeMap<String, String>,
}

/// A version of the agent that its maker signed.
#[derive(Clone, Debug)]
pub struct AgentRelease {
    version: String,
    expires: String,
    list: String,
    signature: String,
    files: BTreeMap<String, String>,
}

impl AgentRelease {
    /// The one that comes with this copy of WPKeep.
    pub fn shipped() -> Result<Self> {
        Self::read(LIST, SIGNATURE, &code())
    }

    /// Makes sure that the list is signed by a key that this code trusts, and
    /// that the files are the ones on it.
    pub(crate) fn read(
        list: &str,
        signature: &str,
        code: &BTreeMap<String, String>,
    ) -> Result<Self> {
        if signature.trim().is_empty() {
            return Err(wrong("This copy of WPKeep has no signed agent."));
        }
        let signature = read_signature(signature)
            .filter(|signature| is_signed(list, signature, code))
            .ok_or_else(|| wrong("The agent in this copy of WPKeep isn't signed by its maker."))?;
        let about: List = serde_json::from_str(list)
            .map_err(|_| wrong("The list of the agent's files can't be read."))?;
        if about.product != PRODUCT
            || about.files != hashes(code)
            || Some(about.version.as_str()) != version_in(code)
        {
            return Err(wrong(
                "The agent in this copy of WPKeep isn't the one that was signed.",
            ));
        }
        Ok(Self {
            version: about.version,
            expires: about.expires,
            list: list.to_owned(),
            signature: BASE64_URL_SAFE_NO_PAD.encode(signature.to_bytes()),
            files: code.clone(),
        })
    }

    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Whether agents still accept it on this day.
    #[must_use]
    pub fn is_current(&self, today: Date) -> bool {
        // Dates in this form sort as text.
        day(today) <= self.expires
    }

    /// Whether an agent with the other version should get this one.
    #[must_use]
    pub fn is_newer_than(&self, version: &str) -> bool {
        match (numbers(&self.version), numbers(version)) {
            (Some(this), Some(other)) => this > other,
            _ => false,
        }
    }

    pub(crate) fn list(&self) -> &str {
        &self.list
    }

    pub(crate) fn signature(&self) -> &str {
        &self.signature
    }

    /// The files that an update sends, by their names in "src".
    pub(crate) fn files(&self) -> impl Iterator<Item = (&str, &str)> {
        self.files.iter().filter_map(|(file, text)| {
            let name = file.strip_prefix("src/")?;
            Some((name, text.as_str()))
        })
    }
}

/// The text to sign for the code in this copy of the repository.
pub fn release_list(expires: Date) -> Result<String> {
    list_of(&code(), &day(expires))
}

pub(crate) fn list_of(code: &BTreeMap<String, String>, expires: &str) -> Result<String> {
    let about = List {
        product: PRODUCT.to_owned(),
        version: version_in(code)
            .filter(|version| numbers(version).is_some())
            .ok_or_else(|| wrong("agent/src/start.php has no version such as 1.2.3."))?
            .to_owned(),
        min_php: OLDEST_PHP.to_owned(),
        expires: expires.to_owned(),
        files: hashes(code),
    };
    serde_json::to_string_pretty(&about)
        .map(|text| text + "\n")
        .map_err(|_| wrong("The list of the agent's files can't be written."))
}

/// Everything that is signed: the code, and the file that picks a version.
pub(crate) fn code() -> BTreeMap<String, String> {
    CODE.iter()
        .filter(|(file, _)| *file == ENTRY || file.starts_with("src/"))
        .map(|(file, text)| ((*file).to_owned(), (*text).to_owned()))
        .collect()
}

fn hashes(code: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    code.iter()
        .map(|(file, text)| (file.clone(), hash(text.as_bytes())))
        .collect()
}

fn version_in(code: &BTreeMap<String, String>) -> Option<&str> {
    let (_, rest) = code
        .get("src/start.php")?
        .split_once("'WPKEEP_AGENT_VERSION', '")?;
    rest.split_once('\'').map(|(version, _)| version)
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let numbers: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    numbers?.try_into().ok()
}

fn day(date: Date) -> String {
    let mut text = String::new();
    let _ = write!(
        text,
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    );
    text
}

/// The keys are read from the agent's own code, so that both trust the same.
fn trusted_keys(code: &BTreeMap<String, String>) -> Vec<VerifyingKey> {
    let text = code.get(KEYS_FILE).map_or("", String::as_str);
    text.lines()
        .filter_map(|line| {
            let line = line.trim().strip_prefix('\'')?;
            read_key(&BASE64_STANDARD.decode(line.split('\'').next()?).ok()?)
        })
        .collect()
}

/// A public key as `ssh-keygen` writes it.
fn read_key(bytes: &[u8]) -> Option<VerifyingKey> {
    let mut parts = Parts(bytes);
    if parts.next()? != b"ssh-ed25519" {
        return None;
    }
    let key = VerifyingKey::from_bytes(parts.next()?.try_into().ok()?).ok()?;
    (parts.0.is_empty() && !key.is_weak()).then_some(key)
}

/// A signature file of `ssh-keygen -Y sign`. Its format is described in
/// OpenSSH's PROTOCOL.sshsig.
pub(crate) fn read_signature(file: &str) -> Option<Signature> {
    let text: String = file
        .trim()
        .strip_prefix("-----BEGIN SSH SIGNATURE-----")?
        .strip_suffix("-----END SSH SIGNATURE-----")?
        .split_whitespace()
        .collect();
    let bytes = BASE64_STANDARD.decode(text).ok()?;
    let mut parts = Parts(bytes.strip_prefix(b"SSHSIG\0\0\0\x01")?);
    let _key = parts.next()?;
    if parts.next()? != PURPOSE.as_bytes()
        || !parts.next()?.is_empty()
        || parts.next()? != b"sha512"
    {
        return None;
    }
    let mut signature = Parts(parts.next()?);
    if signature.next()? != b"ssh-ed25519" {
        return None;
    }
    Signature::from_slice(signature.next()?).ok()
}

fn is_signed(list: &str, signature: &Signature, code: &BTreeMap<String, String>) -> bool {
    let text = signed_text(list);
    trusted_keys(code)
        .iter()
        .any(|key| key.verify_strict(&text, signature).is_ok())
}

/// What `ssh-keygen` really signs.
fn signed_text(list: &str) -> Vec<u8> {
    let mut text = b"SSHSIG".to_vec();
    let hash = Sha512::digest(list.as_bytes());
    let parts: [&[u8]; 4] = [PURPOSE.as_bytes(), b"", b"sha512", &hash];
    for part in parts {
        // All of these are short.
        text.extend_from_slice(&u32::try_from(part.len()).unwrap_or(u32::MAX).to_be_bytes());
        text.extend_from_slice(part);
    }
    text
}

/// Values with their length in front, as SSH has them everywhere.
struct Parts<'a>(&'a [u8]);

impl<'a> Iterator for Parts<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        let (length, rest) = self.0.split_first_chunk::<4>()?;
        let length = usize::try_from(u32::from_be_bytes(*length)).ok()?;
        let (part, rest) = rest.split_at_checked(length)?;
        self.0 = rest;
        Some(part)
    }
}

fn wrong(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::UpdateFailed, message)
}

#[cfg(test)]
pub(crate) mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    fn part(bytes: &[u8]) -> Vec<u8> {
        let mut text = u32::try_from(bytes.len()).unwrap().to_be_bytes().to_vec();
        text.extend_from_slice(bytes);
        text
    }

    fn public(key: &SigningKey) -> Vec<u8> {
        [part(b"ssh-ed25519"), part(key.verifying_key().as_bytes())].concat()
    }

    /// The agent's code with another version and other keys, and changed as
    /// the test likes.
    pub fn code_with(version: &str, keys: &[&SigningKey]) -> BTreeMap<String, String> {
        let mut code = code();
        let old = version_in(&code).unwrap().to_owned();
        let start = code.get_mut("src/start.php").unwrap();
        *start = start.replace(&format!("'{old}'"), &format!("'{version}'"));
        let lines: String = keys
            .iter()
            .map(|key| format!("        '{}',\n", BASE64_STANDARD.encode(public(key))))
            .collect();
        let file = code.get_mut(KEYS_FILE).unwrap();
        let (before, _) = file.split_once("KEYS = [\n").unwrap();
        *file = format!("{before}KEYS = [\n{lines}    ];\n}}\n");
        code
    }

    /// Does what `ssh-keygen -Y sign` does.
    pub fn sign(list: &str, key: &SigningKey) -> String {
        let signature = key.sign(&signed_text(list)).to_bytes();
        let signature = [part(b"ssh-ed25519"), part(&signature)].concat();
        let file = [
            b"SSHSIG\0\0\0\x01".to_vec(),
            part(&public(key)),
            part(PURPOSE.as_bytes()),
            part(b""),
            part(b"sha512"),
            part(&signature),
        ]
        .concat();
        format!(
            "-----BEGIN SSH SIGNATURE-----\n{}\n-----END SSH SIGNATURE-----\n",
            BASE64_STANDARD.encode(file)
        )
    }

    fn key(number: u8) -> SigningKey {
        SigningKey::from_bytes(&[number; 32])
    }

    #[test]
    fn a_shipped_release_is_the_code_that_is_here() {
        // There is none before the first one is signed.
        if !SIGNATURE.trim().is_empty() {
            AgentRelease::shipped().unwrap();
        }
    }

    #[test]
    fn a_release_counts_only_with_a_trusted_key_and_the_same_files() {
        let code = code_with("1.2.3", &[&key(1), &key(2)]);
        let list = list_of(&code, "2027-01-31").unwrap();
        for trusted in [key(1), key(2)] {
            let release = AgentRelease::read(&list, &sign(&list, &trusted), &code).unwrap();
            assert_eq!(release.version(), "1.2.3");
            assert!(release.files().any(|(name, _)| name == "start.php"));
            assert!(!release.files().any(|(name, _)| name.contains("agent.php")));
        }

        let good = sign(&list, &key(1));
        let read = |list: &str, signature: &str, code: &BTreeMap<String, String>| {
            AgentRelease::read(list, signature, code).unwrap_err().code
        };
        let failed = ErrorCode::UpdateFailed;
        assert_eq!(read(&list, &sign(&list, &key(3)), &code), failed);
        assert_eq!(read(&list, "", &code), failed);
        assert_eq!(read(&list.replace("2027", "2099"), &good, &code), failed);
        let other = good.replace("SSH SIGNATURE", "SIGNATURE");
        assert_eq!(read(&list, &other, &code), failed);
        let mut changed = code.clone();
        changed.get_mut("src/Agent.php").unwrap().push('\n');
        assert_eq!(read(&list, &good, &changed), failed);
        changed = code.clone();
        changed.insert("src/More.php".to_owned(), String::new());
        assert_eq!(read(&list, &good, &changed), failed);
    }

    /// The signature is from OpenSSH 9.6, with a key that was made for this.
    #[test]
    fn it_reads_what_ssh_keygen_writes() {
        let public = include_str!("../tests/release/key.pub");
        let key = public.split(' ').nth(1).unwrap();
        let key = read_key(&BASE64_STANDARD.decode(key).unwrap()).unwrap();
        let signature = read_signature(include_str!("../tests/release/text.sig")).unwrap();
        let text = include_str!("../tests/release/text");
        assert!(key.verify_strict(&signed_text(text), &signature).is_ok());
        // The same key, for another purpose.
        assert!(read_signature(include_str!("../tests/release/other.sig")).is_none());
    }

    #[test]
    fn versions_and_dates_are_compared_by_number() {
        let code = code_with("1.10.0", &[&key(1)]);
        let list = list_of(&code, "2027-01-31").unwrap();
        let release = AgentRelease::read(&list, &sign(&list, &key(1)), &code).unwrap();
        for older in ["1.9.9", "0.99.99"] {
            assert!(release.is_newer_than(older));
        }
        for other in ["1.10.0", "1.10.1", "2.0.0", "", "1.9", "x.y.z"] {
            assert!(!release.is_newer_than(other));
        }
        let day = |month, day| Date::from_calendar_date(2027, month, day).unwrap();
        assert!(release.is_current(day(time::Month::January, 31)));
        assert!(!release.is_current(day(time::Month::February, 1)));
    }
}
