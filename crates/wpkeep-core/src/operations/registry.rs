use std::collections::BTreeMap;

use super::{
    CronRun, CronStatus, FilesDelete, FilesDownload, FilesInfo, FilesList, FilesMakeFolder,
    FilesMove, FilesPutBack, FilesRead, FilesReadPrivate, FilesUpload, FilesWrite, PluginsPutBack,
    SiteBackup, SiteHealth, SiteRestore, ThemesPutBack,
    catalog::{
        PluginsActivate, PluginsDeactivate, PluginsList, PluginsUpdate, SiteCheck, SystemInfo,
        ThemesActivate, ThemesList, ThemesUpdate, WordpressUpdate,
    },
};
use crate::contracts::{Operation, OperationDefinition, OperationId, Risk};

/// Every operation this version of WPKeep knows.
#[derive(Debug, Default)]
pub struct Registry {
    definitions: BTreeMap<OperationId, OperationDefinition>,
}

/// A mistake in an operation's definition. It stops the app from starting.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("{0} is defined twice")]
    Duplicate(OperationId),
    #[error("{0} changes a site but gives no way to settle an unknown outcome")]
    CannotSettle(OperationId),
    #[error("{0} settles its outcome with something that is not a known read")]
    BadReconcile(OperationId),
    #[error("{0} is destructive and must not be repeated automatically")]
    RepeatsDestruction(OperationId),
    #[error("{0} must allow at least one attempt")]
    NoAttempts(OperationId),
}

impl Registry {
    /// The operations that ship with WPKeep.
    pub fn standard() -> Result<Self, RegistryError> {
        Self::default()
            .with::<SystemInfo>()?
            .with::<PluginsList>()?
            .with::<ThemesList>()?
            .with::<SiteCheck>()?
            .with::<SiteBackup>()?
            .with::<SiteRestore>()?
            .with::<PluginsActivate>()?
            .with::<PluginsDeactivate>()?
            .with::<ThemesActivate>()?
            .with::<PluginsUpdate>()?
            .with::<ThemesUpdate>()?
            .with::<CronStatus>()?
            .with::<CronRun>()?
            .with::<WordpressUpdate>()?
            .with::<PluginsPutBack>()?
            .with::<ThemesPutBack>()?
            .with::<SiteHealth>()?
            .with::<FilesList>()?
            .with::<FilesInfo>()?
            .with::<FilesRead>()?
            .with::<FilesReadPrivate>()?
            .with::<FilesDownload>()?
            .with::<FilesWrite>()?
            .with::<FilesUpload>()?
            .with::<FilesMakeFolder>()?
            .with::<FilesMove>()?
            .with::<FilesDelete>()?
            .with::<FilesPutBack>()?
            .checked()
    }

    pub fn with<O: Operation>(mut self) -> Result<Self, RegistryError> {
        let definition = OperationDefinition::of::<O>();
        let id = definition.id.clone();
        if definition.retry.max_attempts == 0 {
            return Err(RegistryError::NoAttempts(id));
        }
        if definition.risk == Risk::Destructive && definition.retry.max_attempts > 1 {
            return Err(RegistryError::RepeatsDestruction(id));
        }
        if definition.risk.changes_site()
            && definition.reconcile.is_none()
            && !definition.retry.safe_to_repeat
        {
            return Err(RegistryError::CannotSettle(id));
        }
        if self.definitions.insert(id.clone(), definition).is_some() {
            return Err(RegistryError::Duplicate(id));
        }
        Ok(self)
    }

    /// Checks how operations refer to each other, once all are added.
    pub fn checked(self) -> Result<Self, RegistryError> {
        for definition in self.definitions.values() {
            if let Some(reconcile) = &definition.reconcile {
                let is_read = self
                    .get(reconcile)
                    .is_some_and(|target| target.risk == Risk::Read);
                if !is_read {
                    return Err(RegistryError::BadReconcile(definition.id.clone()));
                }
            }
        }
        Ok(self)
    }

    #[must_use]
    pub fn get(&self, id: &OperationId) -> Option<&OperationDefinition> {
        self.definitions.get(id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &OperationId> {
        self.definitions.keys()
    }
}
