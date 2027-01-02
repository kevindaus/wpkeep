use std::collections::HashSet;

use rusqlite::params;
use wpkeep_core::{
    contracts::{Result, SiteId},
    health::Check,
};

use crate::{
    Database,
    values::{from_word, word},
};

impl Database {
    /// Does nothing when the site was removed in the meantime.
    pub async fn ignore_check(&self, site: SiteId, check: Check, ignored: bool) -> Result<()> {
        self.with(move |sql| {
            let change = if ignored {
                "INSERT OR IGNORE INTO ignored_checks (site_id, name)
                 SELECT id, ?2 FROM sites WHERE id = ?1"
            } else {
                "DELETE FROM ignored_checks WHERE site_id = ?1 AND name = ?2"
            };
            sql.execute(change, params![site.to_string(), word(&check)?])?;
            Ok(())
        })
        .await
    }

    pub async fn ignored_checks(&self) -> Result<HashSet<(SiteId, Check)>> {
        self.with(|sql| {
            let mut statement = sql.prepare("SELECT site_id, name FROM ignored_checks")?;
            let mut rows = statement.query([])?;
            let mut ignored = HashSet::new();
            while let Some(row) = rows.next()? {
                ignored.insert((from_word(row.get(0)?)?, from_word(row.get(1)?)?));
            }
            Ok(ignored)
        })
        .await
    }
}
