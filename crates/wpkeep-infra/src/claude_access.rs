use std::collections::HashSet;

use rusqlite::OptionalExtension;
use wpkeep_core::contracts::{Result, SiteId};

use crate::{Database, values::from_word};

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

impl Database {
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
