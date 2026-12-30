use std::collections::BTreeMap;

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use wpkeep_core::contracts::{AgentId, CredentialRef, ErrorCode, Result, WpKeepError};

use crate::{AgentAddress, AgentPlace, signing::encode};

/// The names of the settings in a connection profile.
pub const URL: &str = "url";
pub const AGENT: &str = "agent";
/// The agent's public key, in base64 for addresses. Missing until the user
/// has agreed to the site.
pub const KEY: &str = "key";
/// When WPKeep made its own key for this agent, in seconds since 1970.
pub const MADE: &str = "made";
/// The reference of a new key that may or may not have replaced the old one.
pub const NEXT: &str = "next";

pub fn read(settings: &BTreeMap<String, String>) -> Result<AgentAddress> {
    let place = place(settings)?;
    let key = settings.get(KEY).ok_or_else(|| {
        WpKeepError::harmless(
            ErrorCode::NotGranted,
            "This site's agent isn't paired yet. Finish adding it.",
        )
    })?;
    let key = BASE64_URL_SAFE_NO_PAD.decode(key).map_err(|_| invalid())?;
    AgentAddress::new(place, &key)
}

/// Where the agent is. Also for one that isn't paired yet.
pub fn place(settings: &BTreeMap<String, String>) -> Result<AgentPlace> {
    if let Some(unknown) = settings
        .keys()
        .find(|name| ![URL, AGENT, KEY, MADE, NEXT].contains(&name.as_str()))
    {
        tracing::warn!(%unknown, "unknown agent setting");
        return Err(invalid());
    }
    let agent: AgentId = parse(settings, AGENT)?.ok_or_else(invalid)?;
    let _: Option<i64> = parse(settings, MADE)?;
    let _: Option<CredentialRef> = parse(settings, NEXT)?;
    AgentPlace::new(settings.get(URL).ok_or_else(invalid)?, agent)
}

pub fn parse<T: std::str::FromStr>(
    settings: &BTreeMap<String, String>,
    name: &str,
) -> Result<Option<T>> {
    settings
        .get(name)
        .map(|value| value.parse().map_err(|_| invalid()))
        .transpose()
}

fn invalid() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidInput,
        "The saved details of this site's agent aren't valid. Remove it and add it again.",
    )
}

pub fn write(address: &AgentAddress) -> BTreeMap<String, String> {
    let mut settings = write_place(address.place());
    settings.insert(KEY.to_owned(), encode(address.key().as_bytes()));
    settings
}

pub fn write_place(place: &AgentPlace) -> BTreeMap<String, String> {
    BTreeMap::from([
        (URL.to_owned(), place.url().to_string()),
        (AGENT.to_owned(), place.agent().to_string()),
    ])
}
