//! Finds a newer release on GitHub and installs it when the user asks.
//!
//! The updater library refuses a package that is not signed with WPKeep's
//! key, or that was signed for another version than the one announced.

use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};

use tauri::{AppHandle, Runtime};
use tauri_plugin_updater::{Error, Update, UpdaterExt};
use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};

use crate::{backend, commands::Started, views::UpdateView};

const CHECK_LIMIT: Duration = Duration::from_secs(30);
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
    /// Held during an installation.
    installing: tokio::sync::Mutex<()>,
}

/// Without a public key no update could be trusted, so none is offered.
pub fn are_set_up<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey")?.as_str())
        .is_some_and(|key| !key.is_empty())
}

impl Updates {
    pub async fn check<R: Runtime>(&self, app: &AppHandle<R>) -> Result<Option<UpdateView>> {
        if !are_set_up(app) {
            return Ok(None);
        }
        let updater = app
            .updater_builder()
            .timeout(CHECK_LIMIT)
            .build()
            .map_err(|error| failed("Updates don't work in this copy of WPKeep.", &error))?;
        let found = match updater.check().await {
            Ok(found) => found,
            // A new release has no packages until GitHub has built them.
            Err(Error::ReleaseNotFound) => None,
            Err(error) => {
                return Err(failed(
                    "WPKeep could not check for updates. Check your internet connection.",
                    &error,
                ));
            }
        };
        let view = found.as_ref().map(|update| UpdateView {
            version: update.version.clone(),
            notes: update.body.clone().unwrap_or_default(),
        });
        *self.found() = found;
        Ok(view)
    }

    /// Installs the update that the last check found, and restarts the app.
    pub async fn install<R: Runtime>(&self, app: &AppHandle<R>, started: &Started) -> Result<()> {
        let _installing = self
            .installing
            .try_lock()
            .map_err(|_| failure("The update is already being installed."))?;
        let mut update = self
            .found()
            .clone()
            .ok_or_else(|| failure("There is no update to install."))?;
        if update.download_url.scheme() != "https" && !cfg!(feature = "update-test") {
            return Err(failure("The update has an unsafe address."));
        }

        no_backup_runs(started)?;
        update.timeout = Some(DOWNLOAD_LIMIT);
        let package = update.download(|_, _| {}, || {}).await.map_err(|error| {
            failed(
                "WPKeep could not download the update, or could not confirm that it is genuine. \
                 Nothing was changed.",
                &error,
            )
        })?;

        let database = backend::database_file(&started.folder);
        let running = started.backend.as_ref().ok();
        // An update may be what repairs an app that could not start, so that
        // is allowed, unless another copy of the app is at work.
        let (_idle, only_copy) = match running {
            Some(backend) => (Some(backend.wait_until_idle().await), None),
            None => (None, Some(backend::only_copy(&started.folder)?)),
        };
        no_backup_runs(started)?;
        if let Err(error) = wpkeep_infra::back_up(&database)
            && running.is_some()
        {
            return Err(error);
        }

        tracing::info!(version = update.version, "installing an update");
        // On Windows this closes the app, and the installer opens it again.
        update.install(package).map_err(|error| {
            failed(
                "WPKeep could not replace its own files. Download the new version from GitHub.",
                &error,
            )
        })?;
        if let Some(backend) = running {
            backend.make_way();
        }
        drop(only_copy);
        app.restart();
    }

    fn found(&self) -> std::sync::MutexGuard<'_, Option<Update>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A backup can take hours, so the user decides instead of waiting for it.
fn no_backup_runs(started: &Started) -> Result<()> {
    match &started.backend {
        Ok(backend) if backend.updates.is_running() => Err(failure(
            "WPKeep is updating a site. Try again when that is done.",
        )),
        Ok(backend) if backend.backups.is_running() => Err(failure(
            "A backup or a restore is running. Install the update when it is done.",
        )),
        _ => Ok(()),
    }
}

fn failure(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::UpdateFailed, message)
}

fn failed(message: &str, error: &Error) -> WpKeepError {
    tracing::warn!(%error, "update problem");
    failure(message)
}
