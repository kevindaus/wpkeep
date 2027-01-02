use std::collections::BTreeMap;

use wpkeep_core::contracts::{ErrorCode, Result, ServerAddress, WpKeepError};

const USUAL_PORT: u16 = 22;
const LONGEST_USER: usize = 128;
const LONGEST_PATH: usize = 1024;

/// Where to log in, and as whom. Every profile that uses SSH has this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub server: ServerAddress,
    pub user: String,
}

/// The settings of an SSH profile, after checking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshSettings {
    pub to: Destination,
    /// Nothing if WPKeep should look for it.
    pub site_folder: Option<String>,
    /// The full location. Nothing if WPKeep should look for it.
    pub wp_cli: Option<String>,
}

impl Destination {
    pub fn read(settings: &BTreeMap<String, String>) -> Result<Self> {
        let text = |name| text(settings, name);
        let port = match text("port") {
            "" => USUAL_PORT,
            port => port
                .parse()
                .map_err(|_| invalid("The port must be between 1 and 65535."))?,
        };
        let user = text("user");
        if user.is_empty() {
            return Err(invalid("Enter the user name for this server."));
        }
        if user.len() > LONGEST_USER || user.starts_with('-') || user.chars().any(char::is_control)
        {
            return Err(invalid("This user name can't be used."));
        }
        Ok(Self {
            server: ServerAddress::new(text("host"), port)?,
            user: user.to_owned(),
        })
    }
}

impl SshSettings {
    pub fn read(settings: &BTreeMap<String, String>) -> Result<Self> {
        let text = |name| text(settings, name);
        Ok(Self {
            to: Destination::read(settings)?,
            site_folder: location(
                text("path"),
                "Enter the site's folder on the server, starting with /.",
            )?,
            wp_cli: location(
                text("wp_cli"),
                "Enter the full location of WP-CLI, starting with /.",
            )?,
        })
    }
}

fn text<'a>(settings: &'a BTreeMap<String, String>, name: &str) -> &'a str {
    settings.get(name).map_or("", |value| value.trim())
}

fn location(path: &str, message: &str) -> Result<Option<String>> {
    if path.is_empty() {
        return Ok(None);
    }
    let trimmed = path.trim_end_matches('/');
    if !path.starts_with('/')
        || trimmed.is_empty()
        || path.len() > LONGEST_PATH
        || path.chars().any(char::is_control)
    {
        return Err(invalid(message));
    }
    Ok(Some(trimmed.to_owned()))
}

fn invalid(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(pairs: &[(&str, &str)]) -> Result<SshSettings> {
        SshSettings::read(
            &pairs
                .iter()
                .chain(&[("path", "/srv/www")])
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        )
    }

    #[test]
    fn a_port_is_optional() {
        let settings = read(&[("host", "example.com"), ("user", "site")]).unwrap();
        assert_eq!(settings.to.server.port(), 22);
        let settings = read(&[("host", "a"), ("user", "site"), ("port", "2222")]).unwrap();
        assert_eq!(settings.to.server.port(), 2222);
    }

    #[test]
    fn locations_are_complete_or_left_to_wpkeep() {
        let read = |path: &str, wp_cli: &str| {
            SshSettings::read(
                &[
                    ("host", "a"),
                    ("user", "a"),
                    ("path", path),
                    ("wp_cli", wp_cli),
                ]
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .into(),
            )
        };
        let settings = read("/srv/my site/", "").unwrap();
        assert_eq!(settings.site_folder.unwrap(), "/srv/my site");
        assert_eq!(settings.wp_cli, None);
        let settings = read("", "/opt/wp").unwrap();
        assert_eq!(settings.site_folder, None);
        assert_eq!(settings.wp_cli.unwrap(), "/opt/wp");
        for (path, wp_cli) in [
            ("/", ""),
            ("www", ""),
            ("~/www", ""),
            ("-x", ""),
            ("/a\nb", ""),
            ("/a", "wp"),
            ("/a", "--require=x"),
        ] {
            assert_eq!(
                read(path, wp_cli).unwrap_err().code,
                ErrorCode::InvalidInput
            );
        }
    }

    #[test]
    fn settings_that_could_mean_something_else_are_refused() {
        for bad in [
            [("host", ""), ("user", "site"), ("port", "")],
            [("host", "a"), ("user", ""), ("port", "")],
            [("host", "a"), ("user", "-l root"), ("port", "")],
            [("host", "a"), ("user", "a\nb"), ("port", "")],
            [("host", "a"), ("user", "site"), ("port", "0")],
            [("host", "a"), ("user", "site"), ("port", "65536")],
            [("host", "a"), ("user", "site"), ("port", "22x")],
        ] {
            assert_eq!(read(&bad).unwrap_err().code, ErrorCode::InvalidInput);
        }
    }
}
