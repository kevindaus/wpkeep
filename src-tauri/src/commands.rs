//! One function per command. Each only translates, and the work happens in
//! the core. A credential can come in here, and none ever goes out.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};
use wpkeep_core::contracts::{
    AdapterKind, BackupId, ConfirmationToken, CredentialKind, ErrorCode, OperationId, ProfileId,
    ProgressListener, SecretBytes, SiteId, WpKeepError,
};
use wpkeep_core::health::Check;
use wpkeep_core::operations::{
    BackupSettings, CronSettings, FileSaved, FilesUploadInput, UpdateSettings,
};

use tauri_plugin_dialog::{DialogExt, FilePath};
use tokio::sync::oneshot::error::RecvError;
use uuid::Uuid;

use wpkeep_infra::{ClaudeAccess, StartedBy};

use crate::{
    backend::Backend,
    chosen_files::ChosenFiles,
    claude::{Claude, open_extension},
    download::usual_name,
    show::show_in_folder,
    updates::{self, Updates},
    views::{
        AgentRemovedView, AgentSiteView, AgentView, AppInfo, BackupSettingsView, BackupView,
        ChosenFileView, ClaudeView, CronSettingsView, CronView, ErrorView, FoundFolderView,
        HealthView, HostKeyView, LogLineView, OldFilesView, OtherSiteView, RecoveryCodeView,
        RestoreView, RunView, SiteBackupView, SiteForm, SiteUpdatesView, SiteView, SoftwareView,
        TransferView, UpdateItem, UpdateRunView, UpdateSettingsView, UpdateView, UptimeView,
        VaultView,
    },
};

const TELL_PROGRESS_EVERY: Duration = Duration::from_millis(150);
/// How far an upload or download is.
const TRANSFER_PROGRESS: &str = "transfer-progress";

pub struct Started {
    /// The backend, or why it could not start.
    pub backend: Result<Arc<Backend>, WpKeepError>,
    pub claude: Result<Arc<Claude>, WpKeepError>,
    /// Where the app keeps its data.
    pub folder: PathBuf,
}

type Answer<T = ()> = Result<T, ErrorView>;

impl Started {
    fn backend(&self) -> Answer<&Backend> {
        match &self.backend {
            Ok(backend) => Ok(backend),
            Err(error) => Err(error.clone().into()),
        }
    }

    fn claude(&self) -> Answer<&Arc<Claude>> {
        match &self.claude {
            Ok(claude) => Ok(claude),
            Err(error) => Err(error.clone().into()),
        }
    }
}

#[tauri::command]
pub fn app_info(app: AppHandle, started: State<'_, Started>) -> AppInfo {
    AppInfo {
        name: "WPKeep".to_owned(),
        version: app.package_info().version.to_string(),
        connection_kinds: started.backend.as_ref().map_or_else(
            |_| Vec::new(),
            |backend| {
                let kinds = backend.connections.kinds();
                kinds.map(ToString::to_string).collect()
            },
        ),
        updates: updates::are_set_up(&app),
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
pub async fn site_connect(app: State<'_, Started>, site: SiteId) -> Answer {
    app.backend()?.connections.connect(site);
    Ok(())
}

#[tauri::command]
pub async fn site_pause(app: State<'_, Started>, site: SiteId, paused: bool) -> Answer {
    Ok(app.backend()?.connections.set_paused(site, paused).await?)
}

#[tauri::command]
pub async fn site_remove(app: State<'_, Started>, site: SiteId) -> Answer {
    Ok(app.backend()?.remove_site(site).await?)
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
    Ok(app.backend()?.test_profile(profile).await?)
}

#[tauri::command]
pub fn connection_log(app: State<'_, Started>, profile: ProfileId) -> Answer<Vec<LogLineView>> {
    let lines = app.backend()?.connections.log(profile)?;
    Ok(lines.into_iter().map(LogLineView::from).collect())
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

/// Replaces the password with WPKeep's own key. The password is never stored.
#[tauri::command]
pub async fn credential_set_up_key(
    app: State<'_, Started>,
    profile: ProfileId,
    password: String,
) -> Answer {
    let password = SecretBytes::new(password.into_bytes());
    Ok(app.backend()?.set_up_key(profile, password).await?)
}

/// Lets the user choose a key file and saves the key. The interface never
/// sees the file or its name. Answers `false` if the user chose nothing.
#[tauri::command]
pub async fn credential_import_key(
    app: State<'_, Started>,
    window: tauri::WebviewWindow,
    profile: ProfileId,
    passphrase: Option<String>,
) -> Answer<bool> {
    let backend = app.backend()?;
    let passphrase = passphrase
        .filter(|passphrase| !passphrase.is_empty())
        .map(|passphrase| SecretBytes::new(passphrase.into_bytes()));

    let mut dialog = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose a private key");
    // Many systems hide this folder, so people can't find it on their own.
    if let Some(folder) = window.path().home_dir().ok().map(|home| home.join(".ssh"))
        && folder.is_dir()
    {
        dialog = dialog.set_directory(folder);
    }
    let (send, chosen) = tokio::sync::oneshot::channel();
    dialog.pick_file(move |file| {
        let _ = send.send(file);
    });
    let Some(file) = chosen_path(chosen.await) else {
        return Ok(false);
    };
    backend.import_key(profile, &file, passphrase).await?;
    Ok(true)
}

/// Folders with WordPress that an SSH or SFTP login can see.
#[tauri::command]
pub async fn profile_find_sites(
    app: State<'_, Started>,
    profile: ProfileId,
) -> Answer<Vec<FoundFolderView>> {
    let found = app.backend()?.find_sites(profile).await?;
    Ok(found.into_iter().map(FoundFolderView::from).collect())
}

/// Adds SFTP with the login that the site's SSH connection uses.
#[tauri::command]
pub async fn sftp_like_ssh(app: State<'_, Started>, site: SiteId) -> Answer<ProfileId> {
    Ok(app.backend()?.add_sftp_like_ssh(site).await?)
}

#[tauri::command]
pub async fn host_key_offered(
    app: State<'_, Started>,
    profile: ProfileId,
) -> Answer<Option<HostKeyView>> {
    Ok(app.backend()?.offered_host_key(profile).await?)
}

#[tauri::command]
pub async fn host_key_accept(
    app: State<'_, Started>,
    profile: ProfileId,
    fingerprint: String,
) -> Answer {
    Ok(app
        .backend()?
        .accept_host_key(profile, &fingerprint)
        .await?)
}

#[tauri::command]
pub fn identity_offered(
    app: State<'_, Started>,
    profile: ProfileId,
) -> Answer<Option<OtherSiteView>> {
    Ok(app.backend()?.other_site(profile))
}

#[tauri::command]
pub async fn identity_accept(app: State<'_, Started>, profile: ProfileId, finding: Uuid) -> Answer {
    Ok(app.backend()?.accept_other_site(profile, finding).await?)
}

#[tauri::command]
pub async fn credential_delete(app: State<'_, Started>, profile: ProfileId) -> Answer {
    Ok(app
        .backend()?
        .connections
        .delete_credential(profile)
        .await?)
}

/// Makes a new agent for a site, and saves it as a ZIP file where the user
/// wants it. Answers `false` if the user chose nothing.
#[tauri::command]
pub async fn agent_save_zip(
    app: State<'_, Started>,
    window: tauri::WebviewWindow,
    site: SiteId,
    address: String,
) -> Answer<bool> {
    let backend = app.backend()?;
    let (send, chosen) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Save the WPKeep agent")
        .set_file_name("wpkeep-agent.zip")
        .save_file(move |file| {
            let _ = send.send(file);
        });
    let Some(target) = chosen_path(chosen.await) else {
        return Ok(false);
    };
    backend.save_agent(site, &address, &target).await?;
    Ok(true)
}

/// Makes a new agent, and puts it on the site over SSH.
#[tauri::command]
pub async fn agent_install(app: State<'_, Started>, site: SiteId, address: String) -> Answer {
    Ok(app.backend()?.agents()?.install(site, &address).await?)
}

/// Asks a new agent which site it is on.
#[tauri::command]
pub async fn agent_check(app: State<'_, Started>, profile: ProfileId) -> Answer<AgentSiteView> {
    Ok(app.backend()?.agents()?.check(profile).await?.into())
}

/// Call this once the user has agreed to what `agent_check` found.
#[tauri::command]
pub async fn agent_confirm(app: State<'_, Started>, profile: ProfileId) -> Answer {
    Ok(app.backend()?.agents()?.confirm(profile).await?)
}

#[tauri::command]
pub async fn agent_about(app: State<'_, Started>, profile: ProfileId) -> Answer<AgentView> {
    Ok(app.backend()?.agents()?.about(profile).await?.into())
}

#[tauri::command]
pub async fn agent_update(app: State<'_, Started>, profile: ProfileId) -> Answer {
    Ok(app.backend()?.agents()?.update(profile).await?)
}

/// With `anyway`, WPKeep forgets an agent that it can't reach.
#[tauri::command]
pub async fn agent_remove(
    app: State<'_, Started>,
    profile: ProfileId,
    anyway: bool,
) -> Answer<AgentRemovedView> {
    let removed = app.backend()?.agents()?.remove(profile, anyway).await?;
    Ok(removed.into())
}

/// Call this once the user has agreed. The answer works once, soon, and only
/// for this site and this input.
#[tauri::command]
pub fn operation_confirm(
    app: State<'_, Started>,
    site: SiteId,
    operation: OperationId,
    input: Value,
) -> Answer<ConfirmationToken> {
    Ok(app.backend()?.confirm(site, &operation, input)?)
}

#[tauri::command]
pub async fn operation_run(
    app: State<'_, Started>,
    request: String,
    site: SiteId,
    operation: OperationId,
    input: Value,
    confirmation: Option<ConfirmationToken>,
) -> Answer<RunView> {
    let outcome = app
        .backend()?
        .run(request, site, operation, input, confirmation)
        .await?;
    RunView::from_outcome(outcome)
}

#[tauri::command]
pub fn operation_cancel(app: State<'_, Started>, request: String) -> Answer {
    app.backend()?.cancel(&request);
    Ok(())
}

#[tauri::command]
pub async fn software_list(app: State<'_, Started>) -> Answer<Vec<SoftwareView>> {
    Ok(app.backend()?.software().await?)
}

/// Only for updates that the user has agreed to.
#[tauri::command]
pub async fn site_updates_start(
    app: State<'_, Started>,
    site: SiteId,
    items: Vec<UpdateItem>,
) -> Answer {
    Ok(app.backend()?.start_updates(site, items)?)
}

#[tauri::command]
pub fn site_updates_list(app: State<'_, Started>) -> Answer<Vec<UpdateRunView>> {
    Ok(app.backend()?.updates.list())
}

/// Answers once the updates of the site have ended.
#[tauri::command]
pub async fn site_updates_wait(app: State<'_, Started>, site: SiteId) -> Answer<UpdateRunView> {
    Ok(app.backend()?.updates.wait(site).await?)
}

/// An update that has begun still finishes.
#[tauri::command]
pub fn site_updates_stop(app: State<'_, Started>, site: SiteId) -> Answer {
    app.backend()?.updates.stop(site);
    Ok(())
}

#[tauri::command]
pub async fn auto_updates_overview(app: State<'_, Started>) -> Answer<Vec<SiteUpdatesView>> {
    Ok(app.backend()?.updates.overview().await?)
}

/// Without a site, the settings of all sites that have none of their own.
#[tauri::command]
pub async fn auto_updates_settings(
    app: State<'_, Started>,
    site: Option<SiteId>,
) -> Answer<UpdateSettingsView> {
    Ok(app.backend()?.updates.settings(site).await?)
}

/// The user agreed to have exactly these sites updated in this way.
#[tauri::command]
pub async fn auto_updates_save(
    app: State<'_, Started>,
    settings: UpdateSettings,
    sites: Vec<SiteId>,
) -> Answer {
    Ok(app.backend()?.updates.set_shared(settings, sites).await?)
}

/// Without settings, the site uses those for all sites.
#[tauri::command]
pub async fn auto_updates_save_site(
    app: State<'_, Started>,
    site: SiteId,
    settings: Option<UpdateSettings>,
    covered: bool,
) -> Answer {
    let updates = &app.backend()?.updates;
    Ok(updates.set_own(site, settings, covered).await?)
}

/// After the user has looked at a site that an update may have broken.
#[tauri::command]
pub async fn auto_updates_continue(app: State<'_, Started>, site: SiteId) -> Answer {
    Ok(app.backend()?.updates.go_on(site).await?)
}

/// The newest first, with the ones that the user started.
#[tauri::command]
pub async fn auto_updates_history(
    app: State<'_, Started>,
    site: SiteId,
) -> Answer<Vec<UpdateRunView>> {
    Ok(app.backend()?.updates.history(site).await?)
}

/// The newest first.
#[tauri::command]
pub async fn backup_list(app: State<'_, Started>, site: SiteId) -> Answer<Vec<BackupView>> {
    Ok(app.backend()?.backups.list(site).await?)
}

#[tauri::command]
pub async fn backup_start(
    app: State<'_, Started>,
    site: SiteId,
    before_update: bool,
) -> Answer<BackupId> {
    let by = if before_update {
        StartedBy::Update
    } else {
        StartedBy::Hand
    };
    Ok(app.backend()?.start_backup(site, by).await?)
}

/// Answers once the backup is complete, and fails if it isn't.
#[tauri::command]
pub async fn backup_wait(app: State<'_, Started>, backup: BackupId) -> Answer {
    Ok(app.backend()?.backups.wait(backup).await?)
}

#[tauri::command]
pub fn uptime_list(app: State<'_, Started>) -> Answer<Vec<UptimeView>> {
    Ok(app.backend()?.uptime.list())
}

#[tauri::command]
pub async fn uptime_check(app: State<'_, Started>, site: SiteId) -> Answer {
    Ok(app.backend()?.uptime.check_now(site).await?)
}

/// Checks a site after its code changed, a few seconds later. Nothing if the
/// site is paused.
#[tauri::command]
pub async fn uptime_check_change(
    app: State<'_, Started>,
    site: SiteId,
) -> Answer<Option<UptimeView>> {
    Ok(app.backend()?.uptime.check_change(site).await?)
}

/// Every site that was checked, with what is wrong with it.
#[tauri::command]
pub async fn health_list(app: State<'_, Started>) -> Answer<Vec<HealthView>> {
    Ok(app.backend()?.health.list().await?)
}

/// Checks a site now. The list then has the result. `request` is for
/// `operation_cancel`.
#[tauri::command]
pub async fn health_check(app: State<'_, Started>, request: String, site: SiteId) -> Answer {
    Ok(app.backend()?.check_health(request, site).await?)
}

/// Hides one finding of a site, or shows it again.
#[tauri::command]
pub async fn health_ignore(
    app: State<'_, Started>,
    site: SiteId,
    check: Check,
    ignored: bool,
) -> Answer {
    Ok(app.backend()?.health.ignore(site, check, ignored).await?)
}

/// How WPKeep last asked the site to run its tasks. Nothing if it didn't.
#[tauri::command]
pub fn cron_last(app: State<'_, Started>, site: SiteId) -> Answer<Option<CronView>> {
    Ok(app.backend()?.cron.last(site))
}

#[tauri::command]
pub async fn cron_run(
    app: State<'_, Started>,
    site: SiteId,
    confirmation: Option<ConfirmationToken>,
) -> Answer<CronView> {
    Ok(app.backend()?.run_cron(site, confirmation).await?)
}

#[tauri::command]
pub async fn cron_settings(
    app: State<'_, Started>,
    site: Option<SiteId>,
) -> Answer<CronSettingsView> {
    Ok(app.backend()?.cron.settings(site).await?)
}

/// Without settings, the site uses those for all live sites.
#[tauri::command]
pub async fn cron_settings_save(
    app: State<'_, Started>,
    site: Option<SiteId>,
    settings: Option<CronSettings>,
) -> Answer {
    Ok(app.backend()?.cron.set_settings(site, settings).await?)
}

/// What the user can add to the server's own cron.
#[tauri::command]
pub fn cron_server_line(app: State<'_, Started>, site: SiteId) -> Answer<String> {
    Ok(app.backend()?.cron.server_line(site)?)
}

#[tauri::command]
pub async fn backup_overview(app: State<'_, Started>) -> Answer<Vec<SiteBackupView>> {
    Ok(app.backend()?.backups.overview().await?)
}

#[tauri::command]
pub fn backup_cancel(app: State<'_, Started>, backup: BackupId) -> Answer {
    app.backend()?.backups.cancel(backup);
    Ok(())
}

#[tauri::command]
pub async fn backup_keep(app: State<'_, Started>, backup: BackupId, keep: bool) -> Answer {
    Ok(app.backend()?.backups.keep(backup, keep).await?)
}

#[tauri::command]
pub async fn backup_delete(app: State<'_, Started>, backup: BackupId) -> Answer {
    Ok(app.backend()?.backups.delete(backup).await?)
}

/// Replaces the site with what is in the backup. `name` is the site's name, as
/// the user typed it.
#[tauri::command]
pub async fn backup_restore(app: State<'_, Started>, backup: BackupId, name: String) -> Answer {
    Ok(app.backend()?.restore_backup(backup, &name).await?)
}

#[tauri::command]
pub fn backup_restore_state(app: State<'_, Started>, site: SiteId) -> Answer<Option<RestoreView>> {
    Ok(app.backend()?.backups.restore_state(site))
}

/// Cancels a restore while it can still be cancelled, or forgets one that has
/// ended.
#[tauri::command]
pub fn backup_restore_stop(app: State<'_, Started>, site: SiteId) -> Answer {
    app.backend()?.backups.stop_restore(site);
    Ok(())
}

/// Opens the folder of a backup in the system's file manager.
#[tauri::command]
pub async fn backup_show(app: State<'_, Started>, backup: BackupId) -> Answer {
    let file = app.backend()?.backups.file(backup).await?;
    Ok(show_in_folder(&file)?)
}

/// Copies a file of a site to where the user wants it. Answers `false` if the
/// user chose nothing.
#[tauri::command]
pub async fn file_download(
    app: State<'_, Started>,
    window: tauri::WebviewWindow,
    request: String,
    site: SiteId,
    path: String,
) -> Answer<bool> {
    let backend = app.backend()?;
    let (send, chosen) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Save the file")
        .set_file_name(usual_name(&path))
        .save_file(move |file| {
            let _ = send.send(file);
        });
    let Some(target) = chosen_path(chosen.await) else {
        return Ok(false);
    };
    let progress = tell_progress(window.app_handle(), request.clone());
    backend
        .download_file(request, site, path, &target, progress)
        .await?;
    Ok(true)
}

/// Lets the user choose files to upload. None if the user chose nothing.
#[tauri::command]
pub async fn files_choose(
    chosen: State<'_, ChosenFiles>,
    window: tauri::WebviewWindow,
) -> Answer<Vec<ChosenFileView>> {
    let (send, picked) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose files to upload")
        .pick_files(move |files| {
            let _ = send.send(files);
        });
    let files = picked.await.ok().flatten().unwrap_or_default();
    let paths = files.into_iter().filter_map(|file| file.into_path().ok());
    Ok(chosen.add(paths.collect()))
}

/// The interface doesn't need these files any more.
#[tauri::command]
pub fn files_forget(chosen: State<'_, ChosenFiles>, files: Vec<Uuid>) {
    chosen.forget(&files);
}

/// Copies a file to a site that the user chose or dropped before.
#[tauri::command]
pub async fn file_upload(
    app: State<'_, Started>,
    handle: AppHandle,
    request: String,
    site: SiteId,
    file: Uuid,
    input: FilesUploadInput,
    confirmation: Option<ConfirmationToken>,
) -> Answer<FileSaved> {
    let chosen = handle.state::<ChosenFiles>();
    let path = chosen.path(file)?;
    let progress = tell_progress(&handle, request.clone());
    let saved = app
        .backend()?
        .upload_file(request, site, input, &path, confirmation, progress)
        .await?;
    chosen.forget(&[file]);
    Ok(saved)
}

/// What WPKeep replaced or deleted on a site in the last 30 days, the newest
/// first.
#[tauri::command]
pub async fn old_files_list(app: State<'_, Started>, site: SiteId) -> Answer<Vec<OldFilesView>> {
    let found = app.backend()?.old_files.list(site).await?;
    Ok(found.into_iter().map(OldFilesView::from).collect())
}

/// Tells the interface how far a transfer is, a few times a second.
fn tell_progress(app: &AppHandle, request: String) -> ProgressListener {
    let app = app.clone();
    let told = Mutex::new(None::<Instant>);
    Arc::new(move |progress| {
        let Some(done) = progress.done else { return };
        let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
        if told.is_some_and(|told| told.elapsed() < TELL_PROGRESS_EVERY) {
            return;
        }
        *told = Some(Instant::now());
        let now = TransferView {
            request: request.clone(),
            done,
            total: progress.total,
        };
        let _ = app.emit(TRANSFER_PROGRESS, now);
    })
}

/// Saves a backup as a normal ZIP file where the user wants it. Answers
/// `false` if the user chose nothing.
#[tauri::command]
pub async fn backup_save_copy(
    app: State<'_, Started>,
    window: tauri::WebviewWindow,
    request: String,
    backup: BackupId,
) -> Answer<bool> {
    let file = app.backend()?.backups.file(backup).await?;
    save_copy(app.backend()?, &window, request, &file, None).await
}

/// Lets the user choose a backup file, also one from another computer, and
/// saves it as a normal ZIP file.
#[tauri::command]
pub async fn backup_open_file(
    app: State<'_, Started>,
    window: tauri::WebviewWindow,
    request: String,
    code: String,
) -> Answer<bool> {
    let (send, chosen) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose a WPKeep backup")
        .pick_file(move |file| {
            let _ = send.send(file);
        });
    let Some(file) = chosen_path(chosen.await) else {
        return Ok(false);
    };
    save_copy(app.backend()?, &window, request, &file, Some(&code)).await
}

async fn save_copy(
    backend: &Backend,
    window: &tauri::WebviewWindow,
    request: String,
    file: &Path,
    code: Option<&str>,
) -> Answer<bool> {
    // Fails before the user has to choose a place.
    let name = backend.backups.zip_name(file, code).await?;
    let (send, chosen) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(window)
        .set_title("Save a copy that isn't encrypted")
        .set_file_name(name)
        .save_file(move |file| {
            let _ = send.send(file);
        });
    let Some(target) = chosen_path(chosen.await) else {
        return Ok(false);
    };
    backend
        .save_backup_as_zip(request, file, code, &target)
        .await?;
    Ok(true)
}

fn chosen_path(chosen: Result<Option<FilePath>, RecvError>) -> Option<PathBuf> {
    chosen.ok().flatten()?.into_path().ok()
}

/// Without a site, the settings of all sites that have none of their own.
#[tauri::command]
pub async fn backup_settings(
    app: State<'_, Started>,
    site: Option<SiteId>,
) -> Answer<BackupSettingsView> {
    Ok(app.backend()?.backups.settings(site).await?)
}

#[tauri::command]
pub async fn backup_settings_save(
    app: State<'_, Started>,
    site: Option<SiteId>,
    settings: BackupSettings,
) -> Answer {
    Ok(app.backend()?.backups.set_settings(site, settings).await?)
}

/// The site then uses the settings for all sites.
#[tauri::command]
pub async fn backup_settings_share(app: State<'_, Started>, site: SiteId) -> Answer {
    Ok(app.backend()?.backups.share_settings(site).await?)
}

/// Lets the user choose where new backups go. The window never passes a path.
/// Answers false if the user chose nothing.
#[tauri::command]
pub async fn backup_folder_choose(
    window: tauri::WebviewWindow,
    app: State<'_, Started>,
    site: Option<SiteId>,
) -> Answer<bool> {
    let (send, chosen) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose a folder for new backups")
        .pick_folder(move |folder| {
            let _ = send.send(folder);
        });
    let Some(folder) = chosen_path(chosen.await) else {
        return Ok(false);
    };
    app.backend()?
        .backups
        .set_folder(site, Some(folder))
        .await?;
    Ok(true)
}

#[tauri::command]
pub async fn backup_folder_reset(app: State<'_, Started>, site: Option<SiteId>) -> Answer {
    Ok(app.backend()?.backups.set_folder(site, None).await?)
}

#[tauri::command]
pub async fn recovery_code(app: State<'_, Started>) -> Answer<RecoveryCodeView> {
    Ok(app.backend()?.backups.recovery_code().await?)
}

/// Call this once the user said that they saved the code.
#[tauri::command]
pub async fn recovery_code_saved(app: State<'_, Started>) -> Answer {
    Ok(app.backend()?.backups.recovery_code_was_saved().await?)
}

#[tauri::command]
pub async fn recovery_code_enter(app: State<'_, Started>, code: String) -> Answer {
    Ok(app.backend()?.backups.enter_recovery_code(&code).await?)
}

#[tauri::command]
pub async fn recovery_code_replace(app: State<'_, Started>) -> Answer {
    Ok(app.backend()?.backups.replace_recovery_code().await?)
}

/// What Claude may see, and what it asked for.
#[tauri::command]
pub async fn claude_status(app: State<'_, Started>) -> Answer<ClaudeView> {
    Ok(app.claude()?.view().await?)
}

/// Replaces what Claude may see.
#[tauri::command]
pub async fn claude_save(app: State<'_, Started>, is_on: bool, sites: Vec<SiteId>) -> Answer {
    let sites = sites.into_iter().collect();
    Ok(app
        .claude()?
        .set_access(ClaudeAccess { is_on, sites })
        .await?)
}

/// The user's click on a change that Claude asked for.
#[tauri::command]
pub async fn claude_decide(app: State<'_, Started>, request: Uuid, is_allowed: bool) -> Answer {
    Ok(app.claude()?.decide(request, is_allowed).await?)
}

/// Hands the extension to the Claude app, which asks the user about it.
/// Shares nothing by itself.
#[tauri::command]
pub async fn claude_connect(app: State<'_, Started>) -> Answer {
    Ok(open_extension(&app.folder).await?)
}

#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    updates: State<'_, Updates>,
) -> Answer<Option<UpdateView>> {
    Ok(updates.check(&app).await?)
}

/// Restarts the app when it succeeds, so only a failure ever returns.
#[tauri::command]
pub async fn update_install(
    app: AppHandle,
    updates: State<'_, Updates>,
    started: State<'_, Started>,
) -> Answer {
    Ok(updates.install(&app, &started).await?)
}
