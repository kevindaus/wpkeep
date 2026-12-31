use std::{fmt, time::Duration};

use serde::{Deserialize, Serialize};

use super::files::{FilePath, FilesInfo, LARGEST_TEXT, TRANSFER_LIMIT, hash};
use crate::contracts::{
    CapabilityId, OldFilesId, Operation, OperationId, RetryPolicy, Risk, Validate,
};

/// WPKeep keeps at most this much of what one change replaces or deletes.
pub const LARGEST_COPY: u64 = 200 * 1024 * 1024;
/// Enough for a text, its old version and the check, on a slow line.
const WRITE_LIMIT: Duration = Duration::from_secs(600);
const SMALL_CHANGE_LIMIT: Duration = Duration::from_secs(120);
/// What was uploaded can't be taken back from its source.
const ONCE: RetryPolicy = RetryPolicy {
    max_attempts: 1,
    safe_to_repeat: false,
};

/// Saves a text of at most [`LARGEST_TEXT`]. The old file or the new one is
/// there at any time, and never a part of one.
pub struct FilesWrite;

/// Copies the [`FileSource`](crate::contracts::FileSource) of the run to a
/// site, in the same way as [`FilesWrite`].
pub struct FilesUpload;

/// Makes one new folder.
pub struct FilesMakeFolder;

/// Moves or renames a file, folder or link. It never replaces anything.
pub struct FilesMove;

/// Deletes a file, a folder with everything in it, or a link. What a link
/// leads to stays.
pub struct FilesDelete;

/// Puts back what a change replaced or deleted. What is there now is kept
/// first, as with every other change.
pub struct FilesPutBack;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct FilesWriteInput {
    pub path: String,
    pub text: String,
    /// The hash of the version that the user changed. If the site has another
    /// one by now, nothing happens. Nothing for a new file.
    pub opened: Option<String>,
}

/// Leaves out the text, because it can be a password.
impl fmt::Debug for FilesWriteInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilesWriteInput")
            .field("path", &self.path)
            .field("opened", &self.opened)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct FilesUploadInput {
    pub path: String,
    /// Whether the user agreed to replace a file that has this name.
    pub replace: bool,
    /// Whether the user agreed to lose the old file, because it is larger than
    /// [`LARGEST_COPY`]. A smaller one is kept in any case.
    pub without_copy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct FilesMoveInput {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct FilesDeleteInput {
    pub path: String,
    /// Whether the user agreed that WPKeep keeps no copy. It asks for that
    /// above [`LARGEST_COPY`], or when it can't read everything.
    pub without_copy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct FilesPutBackInput {
    #[cfg_attr(feature = "typescript", ts(type = "string"))]
    pub old: OldFilesId,
    /// Where it was. The user agrees to this place, so it has to be the one
    /// that the copy has.
    pub path: String,
    /// Whether the user agreed to replace a file that is there now. A folder
    /// is never replaced.
    pub replace: bool,
    /// As in [`FilesUploadInput`], for the file that is there now.
    pub without_copy: bool,
}

/// How a file is after [`FilesWrite`] or [`FilesUpload`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FileSaved {
    /// SHA-256 of the bytes that were sent, in lowercase hexadecimal.
    pub hash: String,
    /// Where WPKeep keeps what was there before. Nothing for a new file.
    #[cfg_attr(feature = "typescript", ts(type = "string | null"))]
    pub old: Option<OldFilesId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FilesDeleteOutput {
    /// Where WPKeep keeps what was deleted.
    #[cfg_attr(feature = "typescript", ts(type = "string | null"))]
    pub old: Option<OldFilesId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FilesPutBackOutput {
    /// Where WPKeep keeps what was there before. Nothing if the place was
    /// empty.
    #[cfg_attr(feature = "typescript", ts(type = "string | null"))]
    pub old: Option<OldFilesId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesChangeOutput {}

/// The site's own folder can be looked at, but never replaced, moved or
/// deleted.
fn below_the_site(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("the site's own folder stays as it is".to_owned());
    }
    FilePath {
        path: path.to_owned(),
    }
    .validate()
}

impl Validate for FilesWriteInput {
    fn validate(&self) -> Result<(), String> {
        below_the_site(&self.path)?;
        if self.text.len() > LARGEST_TEXT {
            return Err("the text is larger than 1 MB".to_owned());
        }
        self.opened.as_deref().map_or(Ok(()), hash)
    }
}

impl Validate for FilesUploadInput {
    fn validate(&self) -> Result<(), String> {
        below_the_site(&self.path)
    }
}

impl Validate for FilesMoveInput {
    fn validate(&self) -> Result<(), String> {
        below_the_site(&self.from)?;
        below_the_site(&self.to)?;
        let inside = self.to.strip_prefix(&self.from);
        if inside.is_some_and(|rest| rest.is_empty() || rest.starts_with('/')) {
            return Err("a folder can't move into itself".to_owned());
        }
        Ok(())
    }
}

impl Validate for FilesDeleteInput {
    fn validate(&self) -> Result<(), String> {
        below_the_site(&self.path)
    }
}

impl Validate for FilesPutBackInput {
    fn validate(&self) -> Result<(), String> {
        below_the_site(&self.path)
    }
}

impl Validate for FileSaved {
    fn validate(&self) -> Result<(), String> {
        hash(&self.hash)
    }
}

impl Validate for FilesDeleteOutput {}
impl Validate for FilesPutBackOutput {}
impl Validate for FilesChangeOutput {}

impl Operation for FilesWrite {
    type Input = FilesWriteInput;
    type Output = FileSaved;

    const ID: OperationId = OperationId::from_static("files.write");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = WRITE_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(FilesInfo::ID);
    const REFUSED_ONE_BY_ONE: bool = true;
    const STOPS_ITSELF: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.write")]
    }
}

impl Operation for FilesUpload {
    type Input = FilesUploadInput;
    type Output = FileSaved;

    const ID: OperationId = OperationId::from_static("files.upload");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = TRANSFER_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(FilesInfo::ID);
    const REFUSED_ONE_BY_ONE: bool = true;
    const STOPS_ITSELF: bool = true;
    const LETS_OTHERS_PASS: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.upload")]
    }
}

impl Operation for FilesMakeFolder {
    type Input = FilePath;
    type Output = FilesChangeOutput;

    const ID: OperationId = OperationId::from_static("files.make_folder");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = SMALL_CHANGE_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(FilesInfo::ID);
    const REFUSED_ONE_BY_ONE: bool = true;
    const STOPS_ITSELF: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.make_folder")]
    }
}

impl Operation for FilesMove {
    type Input = FilesMoveInput;
    type Output = FilesChangeOutput;

    const ID: OperationId = OperationId::from_static("files.move");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = SMALL_CHANGE_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(FilesInfo::ID);
    const REFUSED_ONE_BY_ONE: bool = true;
    const STOPS_ITSELF: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.move")]
    }
}

impl Operation for FilesDelete {
    type Input = FilesDeleteInput;
    type Output = FilesDeleteOutput;

    const ID: OperationId = OperationId::from_static("files.delete");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Destructive;
    /// A folder can hold many files, and WPKeep copies them first.
    const TIMEOUT: Duration = TRANSFER_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(FilesInfo::ID);
    const REFUSED_ONE_BY_ONE: bool = true;
    const STOPS_ITSELF: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.delete")]
    }
}

impl Operation for FilesPutBack {
    type Input = FilesPutBackInput;
    type Output = FilesPutBackOutput;

    const ID: OperationId = OperationId::from_static("files.put_back");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = TRANSFER_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(FilesInfo::ID);
    const REFUSED_ONE_BY_ONE: bool = true;
    const STOPS_ITSELF: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("files.put_back")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_site_itself_and_places_outside_are_never_changed() {
        for bad in ["", "..", "a/../..", "/etc/passwd"] {
            let path = bad.to_owned();
            let without_copy = false;
            let delete = FilesDeleteInput { path, without_copy };
            assert!(delete.validate().is_err(), "{bad}");
        }
        let moved = |from: &str, to: &str| {
            FilesMoveInput {
                from: from.to_owned(),
                to: to.to_owned(),
            }
            .validate()
        };
        assert!(moved("a", "a b").is_ok());
        assert!(moved("a/b", "a").is_ok());
        for (from, to) in [
            ("a", "a"),
            ("a", "a/b"),
            ("", "a"),
            ("a", ""),
            ("a", "../a"),
        ] {
            assert!(moved(from, to).is_err(), "{from} to {to}");
        }
    }

    #[test]
    fn a_text_is_limited_and_never_reaches_a_log() {
        let mut write = FilesWriteInput {
            path: "wp-config.php".to_owned(),
            text: "a password".to_owned(),
            opened: Some("0".repeat(64)),
        };
        assert!(write.validate().is_ok());
        assert!(!format!("{write:?}").contains("password"));
        write.opened = Some("0".to_owned());
        assert!(write.validate().is_err());
        write.opened = None;
        write.text = "a".repeat(LARGEST_TEXT + 1);
        assert!(write.validate().is_err());
    }
}
