use async_trait::async_trait;
use rusqlite::{Row, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use wpkeep_core::contracts::{ConnectionProfile, ProfileId, Result, Site, SiteId, SiteStore};

use crate::{Database, database::StorageError};

#[async_trait]
impl SiteStore for Database {
    async fn save_site(&self, site: &Site) -> Result<()> {
        let site = site.clone();
        self.with(move |sql| {
            sql.execute(
                "INSERT INTO sites
                     (id, name, url, environment, linked_site, identity, adapter_order, policy, paused)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (id) DO UPDATE SET
                     name = excluded.name,
                     url = excluded.url,
                     environment = excluded.environment,
                     linked_site = excluded.linked_site,
                     identity = excluded.identity,
                     adapter_order = excluded.adapter_order,
                     policy = excluded.policy,
                     paused = excluded.paused",
                params![
                    site.id.to_string(),
                    site.name,
                    site.url,
                    word(&site.environment)?,
                    site.linked_site.map(|id| id.to_string()),
                    site.identity.as_ref().map(json).transpose()?,
                    json(&site.adapter_order)?,
                    json(&site.policy)?,
                    site.paused,
                ],
            )?;
            Ok(())
        })
        .await
    }

    async fn sites(&self) -> Result<Vec<Site>> {
        self.with(|sql| {
            let mut statement = sql.prepare(
                "SELECT id, name, url, environment, linked_site, identity, adapter_order, policy, paused
                 FROM sites ORDER BY name COLLATE NOCASE, id",
            )?;
            let mut rows = statement.query([])?;
            let mut sites = Vec::new();
            while let Some(row) = rows.next()? {
                sites.push(site(row)?);
            }
            Ok(sites)
        })
        .await
    }

    async fn delete_site(&self, site: SiteId) -> Result<()> {
        self.with(move |sql| {
            sql.execute("DELETE FROM sites WHERE id = ?1", [site.to_string()])?;
            Ok(())
        })
        .await
    }

    async fn save_profile(&self, profile: &ConnectionProfile) -> Result<()> {
        let profile = profile.clone();
        self.with(move |sql| {
            // The site is left alone on purpose. A profile never moves.
            sql.execute(
                "INSERT INTO profiles
                     (id, site_id, kind, enabled, credential, settings, state, last_error, last_checked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (id) DO UPDATE SET
                     kind = excluded.kind,
                     enabled = excluded.enabled,
                     credential = excluded.credential,
                     settings = excluded.settings,
                     state = excluded.state,
                     last_error = excluded.last_error,
                     last_checked_at = excluded.last_checked_at",
                params![
                    profile.id.to_string(),
                    profile.site_id.to_string(),
                    profile.kind.as_str(),
                    profile.enabled,
                    profile.credential.map(|id| id.to_string()),
                    json(&profile.settings)?,
                    word(&profile.state)?,
                    profile.last_error.as_ref().map(word).transpose()?,
                    profile
                        .last_checked_at
                        .map(|at| at.format(&Rfc3339))
                        .transpose()
                        .map_err(|_| StorageError::Format)?,
                ],
            )?;
            Ok(())
        })
        .await
    }

    async fn profiles(&self, site: SiteId) -> Result<Vec<ConnectionProfile>> {
        self.with(move |sql| {
            let mut statement = sql.prepare(
                "SELECT id, site_id, kind, enabled, credential, settings, state, last_error, last_checked_at
                 FROM profiles WHERE site_id = ?1 ORDER BY rowid",
            )?;
            let mut rows = statement.query([site.to_string()])?;
            let mut profiles = Vec::new();
            while let Some(row) = rows.next()? {
                profiles.push(profile(row)?);
            }
            Ok(profiles)
        })
        .await
    }

    async fn delete_profile(&self, profile: ProfileId) -> Result<()> {
        self.with(move |sql| {
            sql.execute("DELETE FROM profiles WHERE id = ?1", [profile.to_string()])?;
            Ok(())
        })
        .await
    }
}

fn site(row: &Row<'_>) -> Result<Site, StorageError> {
    Ok(Site {
        id: from_word(row.get(0)?)?,
        name: row.get(1)?,
        url: row.get(2)?,
        environment: from_word(row.get(3)?)?,
        linked_site: optional(row.get(4)?, from_word)?,
        identity: optional(row.get(5)?, from_json)?,
        adapter_order: from_json(row.get(6)?)?,
        policy: from_json(row.get(7)?)?,
        paused: row.get(8)?,
    })
}

fn profile(row: &Row<'_>) -> Result<ConnectionProfile, StorageError> {
    Ok(ConnectionProfile {
        id: from_word(row.get(0)?)?,
        site_id: from_word(row.get(1)?)?,
        kind: from_word(row.get(2)?)?,
        enabled: row.get(3)?,
        credential: optional(row.get(4)?, from_word)?,
        settings: from_json(row.get(5)?)?,
        state: from_word(row.get(6)?)?,
        last_error: optional(row.get(7)?, from_word)?,
        last_checked_at: optional(row.get(8)?, |at| {
            OffsetDateTime::parse(&at, &Rfc3339).map_err(|_| StorageError::Format)
        })?,
    })
}

fn optional<T>(
    text: Option<String>,
    read: impl FnOnce(String) -> Result<T, StorageError>,
) -> Result<Option<T>, StorageError> {
    text.map(read).transpose()
}

fn json<T: Serialize>(value: &T) -> Result<String, StorageError> {
    serde_json::to_string(value).map_err(|_| StorageError::Format)
}

fn from_json<T: DeserializeOwned>(text: String) -> Result<T, StorageError> {
    serde_json::from_str(&text).map_err(|_| StorageError::Format)
}

/// Stores a plain name or ID without JSON's quotation marks.
fn word<T: Serialize>(value: &T) -> Result<String, StorageError> {
    match serde_json::to_value(value) {
        Ok(Value::String(text)) => Ok(text),
        _ => Err(StorageError::Format),
    }
}

fn from_word<T: DeserializeOwned>(text: String) -> Result<T, StorageError> {
    serde_json::from_value(Value::String(text)).map_err(|_| StorageError::Format)
}
