use std::{fmt, time::Duration};

use serde::{Deserialize, Serialize};

use super::catalog::{READ_LIMIT, READ_RETRY};
use crate::contracts::{CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate};

const LONGEST_PATH: usize = 4096;
const LONGEST_NAME: usize = 1024;
/// One folder shows at most this many files. WordPress never needs more, but a
/// broken cache can leave millions.
pub const MOST_ENTRIES: usize = 10_000;
/// Larger files can only be downloaded.
pub const LARGEST_TEXT: usize = 1024 * 1024;
/// A large file over a slow line takes hours. An adapter gives up much sooner
/// when nothing arrives any more.
pub(super) const TRANSFER_LIMIT: Duration = Duration::from_secs(12 * 60 * 60);

/// What is in one folder of a site.
pub struct FilesList;

/// About one file or folder of a site.
pub struct FilesInfo;

/// The text of one file, unless [`is_private`] says that it can hold secrets.
pub struct FilesRead;

/// The text of a file that can hold passwords or keys. The user agrees each
/// time.
pub struct FilesReadPrivate;

/// Copies one file to the [`FileSink`](crate::contracts::FileSink) of the run.
/// One that can hold secrets is refused.
pub struct FilesDownload;

/// Names a file or folder of a site.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct FilePath {
    /// Starts in the site's own folder, such as `wp-content/uploads`. Empty
    /// for that folder itself.
    pub path: String,
}

impl Validate for FilePath {
    fn validate(&self) -> Result<(), String> {
        if self.path.is_empty() {
            return Ok(());
        }
        if self.path.len() > LONGEST_PATH || self.path.contains('\0') {
            return Err("this path can't be used".to_owned());
        }
        // Refuses a leading or double slash too, because both leave a part empty.
        let is_plain = |part: &str| !matches!(part, "" | "." | "..");
        if self.path.split('/').all(is_plain) {
            Ok(())
        } else {
            Err("a path must stay in the site's folder".to_owned())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FilesListOutput {
    /// In the order of the server.
    pub entries: Vec<FileEntry>,
    /// There are more than [`MOST_ENTRIES`], and the rest is left out.
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FilesInfoOutput {
    /// Nothing if there is no such file or folder.
    pub entry: Option<FileEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FileEntry {
    pub name: String,
    /// Old servers can have names that aren't text. `name` then only
    /// resembles the real one, and the file can't be opened by it.
    pub is_exact_name: bool,
    pub kind: FileKind,
    #[cfg_attr(feature = "typescript", ts(type = "number | null"))]
    pub size: Option<u64>,
    /// In seconds since 1970.
    pub modified: Option<u32>,
    /// The Unix rights, such as 0o644.
    pub rights: Option<u32>,
    /// Only for a link.
    pub link: Option<FileLink>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    File,
    Folder,
    Link,
    /// Such as a socket or a device.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FileLink {
    /// As the link itself says it.
    pub target: String,
    pub leads: LinkLeads,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LinkLeads {
    ToFile,
    ToFolder,
    /// Out of the site's folder. WPKeep never follows it.
    Outside,
    Nowhere,
    /// The folder has too many links to follow each.
    Unchecked,
}

impl Validate for FileEntry {
    fn validate(&self) -> Result<(), String> {
        if self.name.contains(['/', '\0']) || self.name.len() > LONGEST_NAME {
            return Err("a file name isn't valid".to_owned());
        }
        if (self.kind == FileKind::Link) != self.link.is_some() {
            return Err("only a link has a target".to_owned());
        }
        match &self.link {
            Some(link) if link.target.len() > 3 * LONGEST_PATH => {
                Err("a link's target is too long".to_owned())
            }
            _ => Ok(()),
        }
    }
}

impl Validate for FilesListOutput {
    fn validate(&self) -> Result<(), String> {
        if self.entries.len() > MOST_ENTRIES {
            return Err("too many files".to_owned());
        }
        for entry in &self.entries {
            entry.validate()?;
            if matches!(entry.name.as_str(), "" | "." | "..") {
                return Err("a file name isn't valid".to_owned());
            }
        }
        Ok(())
    }
}

impl Validate for FilesInfoOutput {
    fn validate(&self) -> Result<(), String> {
        self.entry.as_ref().map_or(Ok(()), Validate::validate)
    }
}

/// What a file holds. The largest is [`LARGEST_TEXT`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FileText {
    /// Nothing if the file isn't text in UTF-8, such as a picture.
    pub text: Option<String>,
    /// SHA-256 of the bytes, in lowercase hexadecimal. Shows later whether the
    /// file is still the same.
    pub hash: String,
}

/// Leaves out the text, because it can be a password.
impl fmt::Debug for FileText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileText")
            .field("hash", &self.hash)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesDownloadOutput {
    pub bytes: u64,
    /// Like [`FileText::hash`].
    pub hash: String,
}

pub(super) fn hash(value: &str) -> Result<(), String> {
    let usual = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if value.len() == 64 && value.bytes().all(usual) {
        Ok(())
    } else {
        Err("a checksum isn't valid".to_owned())
    }
}

impl Validate for FileText {
    fn validate(&self) -> Result<(), String> {
        if self
            .text
            .as_ref()
            .is_some_and(|text| text.len() > LARGEST_TEXT)
        {
            return Err("the file is too large".to_owned());
        }
        hash(&self.hash)
    }
}

impl Validate for FilesDownloadOutput {
    fn validate(&self) -> Result<(), String> {
        hash(&self.hash)
    }
}

/// Whether a file can hold passwords or keys, going by its path in the site's
/// folder. An adapter must ask this about the file that a link leads to.
#[must_use]
pub fn is_private(path: &str) -> bool {
    let path = path.to_lowercase();
    // Everything of WPKeep's agent, whose folder has a secret name as well.
    if path
        .split('/')
        .any(|part| part.starts_with("wpkeep-agent-"))
    {
        return true;
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    let is_key = [".key", ".pem", ".p12", ".pfx", ".ppk"]
        .iter()
        .any(|ending| name.ends_with(ending))
        || (name.starts_with("id_") && !name.ends_with(".pub"));
    // Copies count too, such as `wp-config.php.bak` and `.env.old`.
    let is_settings = name != "wp-config-sample.php"
        && [
            "wp-config",
            ".wp-config",
            "wp-salt",
            ".env",
            ".htpasswd",
            ".my.cnf",
        ]
        .iter()
        .any(|start| name.starts_with(start));
    is_key || is_settings
}

impl Operation for FilesList {
    type Input = FilePath;
    type Output = FilesListOutput;

    const ID: OperationId = OperationId::from_static("files.list");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;
    const REFUSED_ONE_BY_ONE: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.list")]
    }
}

impl Operation for FilesInfo {
    type Input = FilePath;
    type Output = FilesInfoOutput;

    const ID: OperationId = OperationId::from_static("files.info");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;
    const REFUSED_ONE_BY_ONE: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.info")]
    }
}

impl Operation for FilesRead {
    type Input = FilePath;
    type Output = FileText;

    const ID: OperationId = OperationId::from_static("files.read");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;
    const REFUSED_ONE_BY_ONE: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.read")]
    }
}

impl Operation for FilesReadPrivate {
    type Input = FilePath;
    type Output = FileText;

    const ID: OperationId = OperationId::from_static("files.read_private");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Sensitive;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;
    const REFUSED_ONE_BY_ONE: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.read_private")]
    }
}

impl Operation for FilesDownload {
    type Input = FilePath;
    type Output = FilesDownloadOutput;

    const ID: OperationId = OperationId::from_static("files.download");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = TRANSFER_LIMIT;
    // The part that was already written can't be taken back.
    const RETRY: RetryPolicy = RetryPolicy {
        max_attempts: 1,
        safe_to_repeat: true,
    };
    const REFUSED_ONE_BY_ONE: bool = true;
    const LETS_OTHERS_PASS: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.download")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_can_not_leave_the_site() {
        let check = |path: &str| {
            FilePath {
                path: path.to_owned(),
            }
            .validate()
        };
        for good in [
            "",
            "wp-content",
            "wp-content/it's a \"file\".txt",
            "..a/b..",
            "日本",
        ] {
            assert_eq!(check(good), Ok(()), "{good}");
        }
        for bad in [
            "/", "/etc", "..", "a/../b", "a/..", "./a", "a//b", "a/", "a\0b",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
        assert!(check(&"a/".repeat(3000)).is_err());
    }

    #[test]
    fn a_server_can_not_invent_names_that_lead_elsewhere() {
        let entry = |name: &str| FileEntry {
            name: name.to_owned(),
            is_exact_name: true,
            kind: FileKind::File,
            size: None,
            modified: None,
            rights: None,
            link: None,
        };
        let list = |name| FilesListOutput {
            entries: vec![entry(name)],
            has_more: false,
        };
        assert!(list("index.php").validate().is_ok());
        for bad in ["", ".", "..", "a/b", "../x"] {
            assert!(list(bad).validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn files_with_secrets_are_recognized() {
        for private in [
            "wp-config.php",
            "blog/WP-Config.php.bak",
            ".wp-config.php.swp",
            "wp-salt.php",
            ".env",
            "app/.env.production",
            "ssl/site.key",
            "certificate.PEM",
            ".ssh/id_ed25519",
            ".htpasswd",
            "wpkeep-agent-0a1b2c3d/keys.php",
        ] {
            assert!(is_private(private), "{private}");
        }
        for open in [
            "",
            "wp-config-sample.php",
            "index.php",
            "id_ed25519.pub",
            "wp-content/environment.php",
            "wp-content/keyboard.js",
            ".htaccess",
        ] {
            assert!(!is_private(open), "{open}");
        }
    }

    #[test]
    fn a_text_never_reaches_a_log() {
        let file = FileText {
            text: Some("a password".to_owned()),
            hash: "0".repeat(64),
        };
        assert!(!format!("{file:?}").contains("password"));
        assert!(file.validate().is_ok());
    }
}
