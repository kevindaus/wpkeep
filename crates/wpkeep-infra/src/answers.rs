use rusqlite::params;
use serde_json::Value;
use time::OffsetDateTime;
use wpkeep_core::contracts::{OperationId, Result, SiteId};

use crate::{
    Database,
    values::{from_json, from_time, from_word, json, time},
};

/// What a site last answered to a read.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedAnswer {
    pub site: SiteId,
    pub operation: OperationId,
    pub answer: Value,
    pub read_at: OffsetDateTime,
}

impl Database {
    /// Replaces the site's earlier answer. Does nothing when the site was
    /// removed in the meantime.
    pub async fn save_answer(&self, saved: SavedAnswer) -> Result<()> {
        self.with(move |sql| {
            sql.execute(
                "INSERT OR REPLACE INTO saved_answers (site_id, operation, answer, read_at)
                 SELECT id, ?2, ?3, ?4 FROM sites WHERE id = ?1",
                params![
                    saved.site.to_string(),
                    saved.operation.as_str(),
                    json(&saved.answer)?,
                    time(saved.read_at)?,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn saved_answers(&self) -> Result<Vec<SavedAnswer>> {
        self.with(|sql| {
            let mut statement =
                sql.prepare("SELECT site_id, operation, answer, read_at FROM saved_answers")?;
            let mut rows = statement.query([])?;
            let mut answers = Vec::new();
            while let Some(row) = rows.next()? {
                answers.push(SavedAnswer {
                    site: from_word(row.get(0)?)?,
                    operation: from_word(row.get(1)?)?,
                    answer: from_json(row.get(2)?)?,
                    read_at: from_time(row.get(3)?)?,
                });
            }
            Ok(answers)
        })
        .await
    }
}
