//! Restores a site from one of its backups. ADR 21 has the rules.

use std::{
    sync::{Arc, MutexGuard, PoisonError},
    time::Instant,
};

use tokio_util::sync::CancellationToken;
use wpkeep_core::{
    contracts::{
        BackupId, ConnectionExt, ErrorCode, ExecuteOptions, Operation, Progress, Result, Risk,
        SiteId, WpKeepError,
    },
    operations::{
        NoInput, RESTORE_BEGINS, SiteBackupInput, SiteCheck, SiteRestore, SiteRestoreInput,
    },
};
use wpkeep_infra::{
    BackupContent, BackupRecord, BackupState, StartedBy, about_backup, check_backup,
};

use super::{Backups, TELL_EVERY, refused};
use crate::views::{RestoreStage, RestoreView};

pub(super) type Restores = std::collections::HashMap<SiteId, Restoring>;

/// A restore that runs, or how the last one ended.
pub(super) struct Restoring {
    view: RestoreView,
    cancel: CancellationToken,
    told_at: Instant,
}

impl Restoring {
    pub fn is_active(&self) -> bool {
        self.view.stage.is_active()
    }
}

impl Backups {
    /// Starts a restore and returns at once. `name` is what the user typed to
    /// confirm which site they mean.
    pub async fn restore(self: &Arc<Self>, id: BackupId, name: &str) -> Result<()> {
        let backup = self.finished(id).await?;
        let site = backup.site_id;
        let snapshot = self.connections.site(site)?;
        if name.trim() != snapshot.site.name.trim() {
            return Err(refused("That isn't the name of this site."));
        }
        if backup.state != BackupState::Complete {
            return Err(refused(
                "This backup isn't complete, so it can't be restored.",
            ));
        }
        let can_restore = snapshot.profiles.iter().any(|profile| {
            profile.enabled && self.connections.handles(&profile.kind, &SiteRestore::ID)
        });
        if !can_restore {
            return Err(refused("Restoring needs an SSH connection."));
        }
        if snapshot.site.paused || !snapshot.site.policy.allows(Risk::Destructive) {
            return Err(WpKeepError::harmless(
                ErrorCode::PolicyBlocked,
                "This site is paused, or its settings don't allow this.",
            ));
        }
        if self.dispatcher.is_held(site) {
            return Err(refused("WPKeep is updating this site."));
        }
        let cancel = CancellationToken::new();
        {
            // In this order everywhere.
            let running = self.running();
            let mut restores = self.restores();
            if running.values().any(|other| other.site == site) {
                return Err(refused(
                    "WPKeep is backing up this site. Wait until that is done.",
                ));
            }
            if restores.get(&site).is_some_and(Restoring::is_active) {
                return Err(refused("WPKeep is already restoring this site."));
            }
            restores.insert(
                site,
                Restoring {
                    view: RestoreView {
                        backup: id,
                        from: backup.started_at,
                        stage: RestoreStage::Checking,
                        done: 0,
                        total: None,
                        problem: None,
                    },
                    cancel: cancel.clone(),
                    told_at: Instant::now(),
                },
            );
        }
        self.tell();
        let backups = self.clone();
        tokio::spawn(async move {
            let result = backups.put_back(&backup, &cancel).await;
            let (stage, problem) = match result {
                Ok(problem) => (RestoreStage::Done, problem),
                Err(error) if error.code == ErrorCode::Cancelled => (RestoreStage::Cancelled, None),
                Err(error) => (RestoreStage::Failed, Some(error.message)),
            };
            tracing::info!(backup = %backup.id, %site, ?stage, "restore ended");
            if let Some(one) = backups.restores().get_mut(&site) {
                one.view.stage = stage;
                one.view.problem = problem;
            }
            backups.tell_outcome();
        });
        Ok(())
    }

    /// The restore that runs, or how the last one since the start ended.
    #[must_use]
    pub fn restore_state(&self, site: SiteId) -> Option<RestoreView> {
        self.restores().get(&site).map(|one| one.view.clone())
    }

    /// Cancels a restore that hasn't begun to change the site, and forgets one
    /// that has ended.
    pub fn stop_restore(&self, site: SiteId) {
        let mut restores = self.restores();
        let Some(one) = restores.get(&site) else {
            return;
        };
        if one.view.stage.can_stop() {
            one.cancel.cancel();
        } else if !one.view.stage.is_active() {
            restores.remove(&site);
            drop(restores);
            self.tell();
        }
    }

    pub(super) fn is_restoring(&self, site: SiteId) -> bool {
        self.restores().get(&site).is_some_and(Restoring::is_active)
    }

    pub(super) fn restores(&self) -> MutexGuard<'_, Restores> {
        self.restores.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers what is wrong with the site afterwards, if anything is.
    async fn put_back(
        self: &Arc<Self>,
        backup: &BackupRecord,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let site = backup.site_id;
        let code = || async { Ok::<_, WpKeepError>(self.credentials.recovery_code().await?.code) };
        // The file may have been damaged since it was made. Better to know
        // before anything else happens.
        check_backup(&backup.file, code().await?, cancel.clone()).await?;
        let copied = about_backup(&backup.file, code().await?).await?.copied;

        self.reach(site, RestoreStage::BackingUp);
        self.back_up_first(site, &copied, cancel).await?;

        self.reach(site, RestoreStage::Sending);
        let turn = self.turn(site);
        let _turn = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(cancelled()),
            turn = turn.lock() => turn,
        };
        let input = SiteRestoreInput {
            backup: backup.id,
            copied,
            bytes: backup.contents.bytes,
        };
        let question =
            serde_json::to_value(&input).map_err(|_| refused("This backup can't be described."))?;
        let backups = self.clone();
        let options = ExecuteOptions {
            cancel: cancel.clone(),
            // The user typed the site's name.
            confirmation: Some(self.dispatcher.confirm(site, &SiteRestore::ID, question)?),
            // Heard at once, so that nobody can cancel once it has begun.
            on_progress: Some(Arc::new(move |now| backups.follow(site, now))),
            restore: Some(Arc::new(BackupContent::open(&backup.file, code().await?))),
            ..ExecuteOptions::default()
        };
        let connection = self.dispatcher.connection(site)?;
        let result = connection.execute::<SiteRestore>(input, options).await;
        result.result?;

        self.reach(site, RestoreStage::Testing);
        let options = ExecuteOptions::default();
        let test = connection.execute::<SiteCheck>(NoInput {}, options).await;
        Ok(match test.result {
            Ok(found) => found.problem,
            Err(error) => Some(format!(
                "WPKeep couldn't check the site afterwards. {}",
                error.message
            )),
        })
    }

    /// Copies exactly what the restore replaces, whatever the settings say.
    async fn back_up_first(
        self: &Arc<Self>,
        site: SiteId,
        copied: &SiteBackupInput,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let mut saved = self.settings_for(site).await?;
        saved.settings.scope = copied.scope;
        saved.settings.leave_out.clone_from(&copied.leave_out);
        saved
            .settings
            .leave_out_tables
            .clone_from(&copied.leave_out_tables);
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let fresh = self.start_with(site, StartedBy::Restore, saved).await?;
        let waiting = self.wait(fresh);
        tokio::pin!(waiting);
        let result = tokio::select! {
            result = &mut waiting => result,
            () = cancel.cancelled() => {
                self.cancel(fresh);
                // It may have become complete just before.
                let _ = waiting.await;
                Err(cancelled())
            }
        };
        result.map_err(|error| match error.code {
            ErrorCode::Cancelled => error,
            code => WpKeepError::harmless(
                code,
                format!(
                    "WPKeep couldn't back up the site as it is now, so it didn't restore it. {}",
                    error.message
                ),
            ),
        })
    }

    fn follow(&self, site: SiteId, now: Progress) {
        if now.phase == RESTORE_BEGINS {
            self.reach(site, RestoreStage::Restoring);
        } else if let Some(done) = now.done {
            let mut restores = self.restores();
            let Some(one) = restores.get_mut(&site) else {
                return;
            };
            one.view.done = done;
            one.view.total = now.total;
            if one.told_at.elapsed() >= TELL_EVERY {
                one.told_at = Instant::now();
                self.tell();
            }
        }
    }

    fn reach(&self, site: SiteId, stage: RestoreStage) {
        if let Some(one) = self.restores().get_mut(&site) {
            one.view.stage = stage;
        }
        self.tell();
    }
}

fn cancelled() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::Cancelled, "This was cancelled.")
}
