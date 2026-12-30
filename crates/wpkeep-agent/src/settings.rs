use std::collections::BTreeMap;

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};

use crate::{AgentAddress, AgentPlace, signing::encode};

/// The names of the settings in a connection profile.
pub const URL: &str = "url";
pub const AGENT: &str = "agent";
/// The agent's public key, in base64 for addresses.
pub const KEY: &str = "key";

pub fn read(settings: &BTreeMap<String, String>) -> Result<AgentAddress> {
    let get = |name: &str| {
        settings.get(name).map(String::as_str).ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This site's agent isn't paired yet.",
            )
        })
    };
    let invalid = || {
        WpKeepError::harmless(
            ErrorCode::InvalidInput,
            "The saved details of this site's agent aren't valid. Pair it again.",
        )
    };
    if let Some(unknown) = settings
        .keys()
        .find(|name| ![URL, AGENT, KEY].contains(&name.as_str()))
    {
        tracing::warn!(%unknown, "unknown agent setting");
        return Err(invalid());
    }
    let agent = get(AGENT)?.parse().map_err(|_| invalid())?;
    let key = BASE64_URL_SAFE_NO_PAD
        .decode(get(KEY)?)
        .map_err(|_| invalid())?;
    AgentAddress::new(AgentPlace::new(get(URL)?, agent)?, &key)
}

pub fn write(address: &AgentAddress) -> BTreeMap<String, String> {
    let place = address.place();
    BTreeMap::from([
        (URL.to_owned(), place.url().to_string()),
        (AGENT.to_owned(), place.agent().to_string()),
        (KEY.to_owned(), encode(address.key().as_bytes())),
    ])
}
