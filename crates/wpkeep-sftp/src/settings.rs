use std::collections::BTreeMap;

use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};
use wpkeep_ssh::Destination;

const LONGEST_PATH: usize = 1024;

/// The settings of an SFTP profile, after checking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpSettings {
    pub to: Destination,
    /// Where the site is, as the server shows it to this account. Some hosts
    /// show nothing but the site, so this can be `/`. Nothing until the user
    /// has chosen it.
    pub site_folder: Option<String>,
}

impl SftpSettings {
    pub fn read(settings: &BTreeMap<String, String>) -> Result<Self> {
        let path = settings.get("path").map_or("", |path| path.trim());
        Ok(Self {
            to: Destination::read(settings)?,
            site_folder: (!path.is_empty()).then(|| folder(path)).transpose()?,
        })
    }
}

fn folder(path: &str) -> Result<String> {
    let goes_up = path.split('/').any(|part| part == "..");
    if !path.starts_with('/')
        || goes_up
        || path.len() > LONGEST_PATH
        || path.chars().any(char::is_control)
    {
        return Err(WpKeepError::harmless(
            ErrorCode::InvalidInput,
            "Enter the site's folder on the server, starting with /.",
        ));
    }
    let trimmed = path.trim_end_matches('/');
    Ok(if trimmed.is_empty() { "/" } else { trimmed }.to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn read(path: &str) -> Result<Option<String>> {
        let settings = [("host", "example.com"), ("user", "site"), ("path", path)]
            .map(|(name, value)| (name.to_owned(), value.to_owned()));
        Ok(SftpSettings::read(&settings.into())?.site_folder)
    }

    #[test]
    fn the_folder_can_be_the_top_or_unknown_but_never_vague() {
        assert_eq!(read("").unwrap(), None);
        assert_eq!(read("/").unwrap().unwrap(), "/");
        assert_eq!(read(" /www/my site/ ").unwrap().unwrap(), "/www/my site");
        for bad in ["www", "~/www", "/www/../etc", "/a\nb"] {
            assert_eq!(read(bad).unwrap_err().code, ErrorCode::InvalidInput);
        }
    }
}
