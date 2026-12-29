use std::collections::BTreeMap;

use wpkeep_core::contracts::{ErrorCode, Result, ServerAddress, WpKeepError};

const USUAL_PORT: u16 = 22;
const LONGEST_USER: usize = 128;

/// The settings of an SSH profile, after checking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshSettings {
    pub server: ServerAddress,
    pub user: String,
}

impl SshSettings {
    pub fn read(settings: &BTreeMap<String, String>) -> Result<Self> {
        let text = |name: &str| settings.get(name).map_or("", |value| value.trim());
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
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        )
    }

    #[test]
    fn a_port_is_optional() {
        let settings = read(&[("host", "example.com"), ("user", "site")]).unwrap();
        assert_eq!(settings.server.port(), 22);
        let settings = read(&[("host", "a"), ("user", "site"), ("port", "2222")]).unwrap();
        assert_eq!(settings.server.port(), 2222);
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
