//! One function per command. Each only translates, and the work happens in
//! the core. A credential can come in here, and none ever goes out.

use std::{collections::BTreeMap, sync::Arc};

use serde_json::Value;
use tauri::{AppHandle, State};
use wpkeep_core::contracts::{
    AdapterKind, CredentialKind, ErrorCode, OperationId, ProfileId, SecretBytes, SiteId,
    WpKeepError,
};

use crate::{
    backend::{self, Backend},
    views::{AppInfo, ErrorView, RunView, SiteForm, SiteView, VaultView},
};

/// The backend, or why it could not start.
pub struct Started(pub Result<Arc<Backend>, WpKeepError>);

type Answer<T = ()> = Result<T, ErrorView>;

impl Started {
    fn backend(&self) -> Answer<&Backend> {
        match &self.0 {
            Ok(backend) => Ok(backend),
            Err(error) => Err(error.clone().into()),
        }
    }
}

#[tauri::command]
pub fn app_info(app: AppHandle) -> AppInfo {
    AppInfo {
        name: "WPKeep".to_owned(),
        version: app.package_info().version.to_string(),
        connection_kinds: backend::adapters()
            .iter()
            .map(|adapter| adapter.kind().to_string())
            .collect(),
    }
}

#[tauri::command]
pub async fn vault_status(app: State<'_, Started>) -> Answer<VaultView> {
    Ok(app.backend()?.vault_status().await?)
}

#[tauri::command]
pub async fn vault_unlock(app: State<'_, Started>, passphrase: String) -> Answer {
    let passphrase = SecretBytes::new(passphrase.into_bytes());
    Ok(app.backend()?.unlock_vault(passphrase).await?)
}

#[tauri::command]
pub async fn site_list(app: State<'_, Started>, handle: AppHandle) -> Answer<Vec<SiteView>> {
    let sites = app.backend()?.connections.sites();
    #[cfg(feature = "smoke-test")]
    crate::smoke_test::succeed(&handle);
    let _ = handle;
    Ok(sites.into_iter().map(SiteView::from).collect())
}

#[tauri::command]
pub async fn site_add(app: State<'_, Started>, details: SiteForm) -> Answer<SiteId> {
    Ok(app
        .backend()?
        .connections
        .add_site(details.into())
        .await?
        .id)
}

#[tauri::command]
pub async fn site_update(app: State<'_, Started>, site: SiteId, details: SiteForm) -> Answer {
    app.backend()?
        .connections
        .update_site(site, details.into())
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn site_pause(app: State<'_, Started>, site: SiteId, paused: bool) -> Answer {
    Ok(app.backend()?.connections.set_paused(site, paused).await?)
}

#[tauri::command]
pub async fn site_remove(app: State<'_, Started>, site: SiteId) -> Answer {
    Ok(app.backend()?.connections.remove_site(site).await?)
}

#[tauri::command]
pub async fn profile_add(
    app: State<'_, Started>,
    site: SiteId,
    kind: AdapterKind,
    settings: BTreeMap<String, String>,
) -> Answer<ProfileId> {
    Ok(app
        .backend()?
        .connections
        .add_profile(site, kind, settings)
        .await?
        .id)
}

#[tauri::command]
pub async fn profile_update(
    app: State<'_, Started>,
    profile: ProfileId,
    settings: BTreeMap<String, String>,
    enabled: bool,
) -> Answer {
    Ok(app
        .backend()?
        .connections
        .update_profile(profile, settings, enabled)
        .await?)
}

#[tauri::command]
pub async fn profile_remove(app: State<'_, Started>, profile: ProfileId) -> Answer {
    Ok(app.backend()?.connections.remove_profile(profile).await?)
}

#[tauri::command]
pub async fn profile_test(app: State<'_, Started>, profile: ProfileId) -> Answer {
    Ok(app.backend()?.connections.test_profile(profile).await?)
}

#[tauri::command]
pub async fn credential_set(
    app: State<'_, Started>,
    profile: ProfileId,
    kind: CredentialKind,
    secret: String,
) -> Answer {
    let secret = SecretBytes::new(secret.into_bytes());
    if secret.expose().is_empty() {
        return Err(
            WpKeepError::harmless(ErrorCode::InvalidInput, "Enter the password or key.").into(),
        );
    }
    Ok(app
        .backend()?
        .connections
        .set_credential(profile, kind, secret)
        .await?)
}

#[tauri::command]
pub async fn credential_delete(app: State<'_, Started>, profile: ProfileId) -> Answer {
    Ok(app
        .backend()?
        .connections
        .delete_credential(profile)
        .await?)
}

#[tauri::command]
pub async fn operation_run(
    app: State<'_, Started>,
    request: String,
    site: SiteId,
    operation: OperationId,
    input: Value,
) -> Answer<RunView> {
    let outcome = app.backend()?.run(request, site, operation, input).await?;
    RunView::from_outcome(outcome)
}

#[tauri::command]
pub fn operation_cancel(app: State<'_, Started>, request: String) -> Answer {
    app.backend()?.cancel(&request);
    Ok(())
}
