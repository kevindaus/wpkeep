use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::catalog::{READ_LIMIT, READ_RETRY};
use crate::contracts::{CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate};

const LONGEST_PATH: usize = 4096;
const LONGEST_NAME: usize = 1024;
/// One folder shows at most this many files. WordPress never needs more, but a
/// broken cache can leave millions.
pub const MOST_ENTRIES: usize = 10_000;

/// What is in one folder of a site.
pub struct FilesList;

/// About one file or folder of a site.
pub struct FilesInfo;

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
}
