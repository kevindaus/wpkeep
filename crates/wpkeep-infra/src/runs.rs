use async_trait::async_trait;
use rusqlite::{Row, params};
use wpkeep_core::contracts::{OperationRun, Result, RunState, RunStore};

use crate::{
    Database,
    database::StorageError,
    values::{from_time, from_word, optional, time, word},
};

#[async_trait]
impl RunStore for Database {
    async fn save_run(&self, run: &OperationRun) -> Result<()> {
        let run = run.clone();
        self.with(move |sql| {
            sql.execute(
                "INSERT OR REPLACE INTO operation_runs
                     (id, site_id, site_name, operation, adapter, state, error, started_at, ended_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    run.id.to_string(),
                    run.site_id.to_string(),
                    run.site_name,
                    run.operation.as_str(),
                    run.adapter.as_ref().map(|kind| kind.as_str()),
                    word(&run.state)?,
                    run.error.as_ref().map(word).transpose()?,
                    time(run.started_at)?,
                    run.ended_at.map(time).transpose()?,
                ],
            )?;
            Ok(())
        })
        .await
    }

    async fn mark_interrupted_runs(&self) -> Result<()> {
        self.with(|sql| {
            sql.execute(
                "UPDATE operation_runs SET state = ?1 WHERE state = ?2",
                [word(&RunState::OutcomeUnknown)?, word(&RunState::Running)?],
            )?;
            Ok(())
        })
        .await
    }

    async fn recent_runs(&self, limit: u32) -> Result<Vec<OperationRun>> {
        self.with(move |sql| {
            let mut statement = sql.prepare(
                "SELECT id, site_id, site_name, operation, adapter, state, error, started_at, ended_at
                 FROM operation_runs ORDER BY started_at DESC, rowid DESC LIMIT ?1",
            )?;
            let mut rows = statement.query([limit])?;
            let mut runs = Vec::new();
            while let Some(row) = rows.next()? {
                runs.push(run(row)?);
            }
            Ok(runs)
        })
        .await
    }
}

fn run(row: &Row<'_>) -> Result<OperationRun, StorageError> {
    Ok(OperationRun {
        id: from_word(row.get(0)?)?,
        site_id: from_word(row.get(1)?)?,
        site_name: row.get(2)?,
        operation: from_word(row.get(3)?)?,
        adapter: optional(row.get(4)?, from_word)?,
        state: from_word(row.get(5)?)?,
        error: optional(row.get(6)?, from_word)?,
        started_at: from_time(row.get(7)?)?,
        ended_at: optional(row.get(8)?, from_time)?,
    })
}
