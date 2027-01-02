use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};
use time::OffsetDateTime;
use wpkeep_core::contracts::{Result, SiteId};

use crate::{
    Database,
    database::StorageError,
    values::{from_time, from_word, time},
};

const ASKED_KEPT: u32 = 200;

/// What the user lets Claude see. Off at first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClaudeAccess {
    pub is_on: bool,
    /// The sites that the user picked. They stay picked while it is off.
    pub sites: HashSet<SiteId>,
}

impl ClaudeAccess {
    #[must_use]
    pub fn allows(&self, site: SiteId) -> bool {
        self.is_on && self.sites.contains(&site)
    }
}

/// One question from Claude, for the user to look back at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaudeAsked {
    pub at: OffsetDateTime,
    pub tool: String,
    /// The sites it was about. Empty when it was about all shared sites.
    pub site_names: Vec<String>,
    pub was_answered: bool,
    /// What Claude wanted to change, if it wanted that.
    pub change: Option<String>,
    /// Empty while nobody has answered.
    pub outcome: Option<String>,
}

impl Database {
    /// Keeps the newest ones only. Answers the number of the new one.
    pub async fn save_claude_asked(&self, asked: ClaudeAsked) -> Result<i64> {
        self.with(move |sql| {
            sql.execute(
                "INSERT INTO claude_asked (at, tool, site_names, was_answered, change, outcome)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    time(asked.at)?,
                    asked.tool,
                    serde_json::to_string(&asked.site_names).map_err(|_| StorageError::Format)?,
                    asked.was_answered,
                    asked.change,
                    asked.outcome,
                ],
            )?;
            let id = sql.last_insert_rowid();
            sql.execute(
                "DELETE FROM claude_asked WHERE id NOT IN
                     (SELECT id FROM claude_asked ORDER BY id DESC LIMIT ?1)",
                [ASKED_KEPT],
            )?;
            Ok(id)
        })
        .await
    }

    pub async fn save_claude_outcome(&self, id: i64, outcome: String) -> Result<()> {
        self.with(move |sql| {
            sql.execute(
                "UPDATE claude_asked SET outcome = ?2 WHERE id = ?1",
                params![id, outcome],
            )?;
            Ok(())
        })
        .await
    }

    /// The newest first.
    pub async fn claude_asked(&self) -> Result<Vec<ClaudeAsked>> {
        self.with(|sql| {
            let mut statement = sql.prepare(
                "SELECT at, tool, site_names, was_answered, change, outcome
                 FROM claude_asked ORDER BY id DESC",
            )?;
            let mut rows = statement.query([])?;
            let mut all = Vec::new();
            while let Some(row) = rows.next()? {
                all.push(ClaudeAsked {
                    at: from_time(row.get(0)?)?,
                    tool: row.get(1)?,
                    site_names: serde_json::from_str(&row.get::<_, String>(2)?)
                        .map_err(|_| StorageError::Format)?,
                    was_answered: row.get(3)?,
                    change: row.get(4)?,
                    outcome: row.get(5)?,
                });
            }
            Ok(all)
        })
        .await
    }

    pub async fn claude_access(&self) -> Result<ClaudeAccess> {
        self.with(|sql| {
            let is_on = sql
                .query_row("SELECT is_on FROM claude_access", [], |row| row.get(0))
                .optional()?
                .unwrap_or(false);
            let mut statement = sql.prepare("SELECT site_id FROM claude_sites")?;
            let mut rows = statement.query([])?;
            let mut sites = HashSet::new();
            while let Some(row) = rows.next()? {
                sites.insert(from_word(row.get(0)?)?);
            }
            Ok(ClaudeAccess { is_on, sites })
        })
        .await
    }

    /// Leaves out sites that were removed in the meantime.
    pub async fn save_claude_access(&self, access: ClaudeAccess) -> Result<()> {
        self.with(move |sql| {
            sql.execute(
                "INSERT OR REPLACE INTO claude_access (only_row, is_on) VALUES (1, ?1)",
                [access.is_on],
            )?;
            sql.execute("DELETE FROM claude_sites", [])?;
            for site in access.sites {
                sql.execute(
                    "INSERT INTO claude_sites (site_id) SELECT id FROM sites WHERE id = ?1",
                    [site.to_string()],
                )?;
            }
            Ok(())
        })
        .await
    }
}
