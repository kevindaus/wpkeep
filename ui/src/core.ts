// The only file that talks to the Rust core. Each function matches one command.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type { AgentRemovedView } from "./generated/AgentRemovedView";
import type { AgentSiteView } from "./generated/AgentSiteView";
import type { AgentView } from "./generated/AgentView";
import type { AppInfo } from "./generated/AppInfo";
import type { BackupSettings } from "./generated/BackupSettings";
import type { BackupSettingsView } from "./generated/BackupSettingsView";
import type { BackupView } from "./generated/BackupView";
import type { Check } from "./generated/Check";
import type { ChosenFileView } from "./generated/ChosenFileView";
import type { ClaudeView } from "./generated/ClaudeView";
import type { CronSettings } from "./generated/CronSettings";
import type { CronSettingsView } from "./generated/CronSettingsView";
import type { CronStatusOutput } from "./generated/CronStatusOutput";
import type { CronView } from "./generated/CronView";
import type { CredentialKind } from "./generated/CredentialKind";
import type { ErrorView } from "./generated/ErrorView";
import type { FileSaved } from "./generated/FileSaved";
import type { FileText } from "./generated/FileText";
import type { FilesDeleteInput } from "./generated/FilesDeleteInput";
import type { FilesListOutput } from "./generated/FilesListOutput";
import type { FilesMoveInput } from "./generated/FilesMoveInput";
import type { FilesPutBackInput } from "./generated/FilesPutBackInput";
import type { FilesUploadInput } from "./generated/FilesUploadInput";
import type { FilesWriteInput } from "./generated/FilesWriteInput";
import type { FoundFolderView } from "./generated/FoundFolderView";
import type { HealthView } from "./generated/HealthView";
import type { HostKeyView } from "./generated/HostKeyView";
import type { LogLineView } from "./generated/LogLineView";
import type { OldFilesView } from "./generated/OldFilesView";
import type { OtherSiteView } from "./generated/OtherSiteView";
import type { Step } from "./changes";
import type { ErrorCode } from "./generated/ErrorCode";
import type { PluginsListOutput } from "./generated/PluginsListOutput";
import type { PluginsSwitchOutput } from "./generated/PluginsSwitchOutput";
import type { ProfileView } from "./generated/ProfileView";
import type { RecoveryCodeView } from "./generated/RecoveryCodeView";
import type { RunView } from "./generated/RunView";
import type { SiteForm } from "./generated/SiteForm";
import type { RestoreView } from "./generated/RestoreView";
import type { SiteBackupView } from "./generated/SiteBackupView";
import type { SiteUpdatesView } from "./generated/SiteUpdatesView";
import type { SiteView } from "./generated/SiteView";
import type { SiteCheckOutput } from "./generated/SiteCheckOutput";
import type { SoftwareView } from "./generated/SoftwareView";
import type { SystemInfoOutput } from "./generated/SystemInfoOutput";
import type { ThemesListOutput } from "./generated/ThemesListOutput";
import type { TransferView } from "./generated/TransferView";
import type { UpdateItem } from "./generated/UpdateItem";
import type { UpdateRunView } from "./generated/UpdateRunView";
import type { UpdateSettings } from "./generated/UpdateSettings";
import type { UpdateSettingsView } from "./generated/UpdateSettingsView";
import type { UpdateView } from "./generated/UpdateView";
import type { UptimeView } from "./generated/UptimeView";
import type { VaultView } from "./generated/VaultView";
import type { Software } from "./search";

export const appInfo = () => invoke<AppInfo>("app_info");

export const vaultStatus = () => invoke<VaultView>("vault_status");
export const vaultUnlock = (passphrase: string) => invoke<void>("vault_unlock", { passphrase });

export const siteList = () => invoke<SiteView[]>("site_list");
export const siteAdd = (details: SiteForm) => invoke<string>("site_add", { details });
export const siteUpdate = (site: string, details: SiteForm) =>
  invoke<void>("site_update", { site, details });
/** Starts connecting. The site's status says how it goes. */
export const siteConnect = (site: string) => invoke<void>("site_connect", { site });
export const sitePause = (site: string, paused: boolean) =>
  invoke<void>("site_pause", { site, paused });
export const siteRemove = (site: string) => invoke<void>("site_remove", { site });

type Settings = ProfileView["settings"];
export const profileAdd = (site: string, kind: string, settings: Settings) =>
  invoke<string>("profile_add", { site, kind, settings });
export const profileUpdate = (profile: string, settings: Settings, enabled: boolean) =>
  invoke<void>("profile_update", { profile, settings, enabled });
export const profileRemove = (profile: string) => invoke<void>("profile_remove", { profile });
export const profileTest = (profile: string) => invoke<void>("profile_test", { profile });

export const connectionLog = (profile: string) =>
  invoke<LogLineView[]>("connection_log", { profile });

export const credentialSet = (profile: string, kind: CredentialKind, secret: string) =>
  invoke<void>("credential_set", { profile, kind, secret });
/** The core uses the password once and never saves it. */
export const credentialSetUpKey = (profile: string, password: string) =>
  invoke<void>("credential_set_up_key", { profile, password });
/** The core asks for the file. Answers false if the user chose none. */
export const credentialImportKey = (profile: string, passphrase: string) =>
  invoke<boolean>("credential_import_key", { profile, passphrase });
export const credentialDelete = (profile: string) =>
  invoke<void>("credential_delete", { profile });

/** Folders with WordPress that an SSH or SFTP login can see. */
export const profileFindSites = (profile: string) =>
  invoke<FoundFolderView[]>("profile_find_sites", { profile });
/** Adds SFTP with the server and login of the site's SSH connection. */
export const sftpLikeSsh = (site: string) => invoke<string>("sftp_like_ssh", { site });

export const hostKeyOffered = (profile: string) =>
  invoke<HostKeyView | null>("host_key_offered", { profile });
export const hostKeyAccept = (profile: string, fingerprint: string) =>
  invoke<void>("host_key_accept", { profile, fingerprint });
export const identityOffered = (profile: string) =>
  invoke<OtherSiteView | null>("identity_offered", { profile });
export const identityAccept = (profile: string, finding: string) =>
  invoke<void>("identity_accept", { profile, finding });

/** The core asks where to save it. Answers false if the user chose nothing. */
export const agentSaveZip = (site: string, address: string) =>
  invoke<boolean>("agent_save_zip", { site, address });
export const agentInstall = (site: string, address: string) =>
  invoke<void>("agent_install", { site, address });
/** Asks a new agent which site it is on. */
export const agentCheck = (profile: string) =>
  invoke<AgentSiteView>("agent_check", { profile });
/** Only call this once the user has agreed to what `agentCheck` found. */
export const agentConfirm = (profile: string) => invoke<void>("agent_confirm", { profile });
export const agentAbout = (profile: string) => invoke<AgentView>("agent_about", { profile });
export const agentUpdate = (profile: string) => invoke<void>("agent_update", { profile });
/** With `anyway`, WPKeep forgets an agent that it can't reach. */
export const agentRemove = (profile: string, anyway: boolean) =>
  invoke<AgentRemovedView>("agent_remove", { profile, anyway });

/** The core has already checked the answer against this type. */
async function read<T>(operation: string, site: string, request: string): Promise<T> {
  const run = await invoke<RunView>("operation_run", { request, site, operation, input: {} });
  return run.result as T;
}
export async function softwareRead(site: string, request: string): Promise<Software> {
  const info = await read<SystemInfoOutput>("system.info", site, request);
  const { plugins } = await read<PluginsListOutput>("plugins.list", site, request);
  const { themes } = await read<ThemesListOutput>("themes.list", site, request);
  const { problem } = await read<SiteCheckOutput>("site.check", site, request);
  return { info, plugins, themes, problem, read_at: new Date().toISOString() };
}
async function change(site: string, operation: string, input: unknown, request: string) {
  const confirmation = await invoke<string>("operation_confirm", { site, operation, input });
  const run = await invoke<RunView>("operation_run", {
    request,
    site,
    operation,
    input,
    confirmation,
  });
  return run.result;
}
/** Runs a change. Only call this once the user has agreed to it. */
export const siteChange = (site: string, [operation, input]: Step) =>
  change(site, operation, input, crypto.randomUUID()) as Promise<Partial<PluginsSwitchOutput>>;

export type FileChange =
  | ["files.make_folder", { path: string }]
  | ["files.move", FilesMoveInput]
  | ["files.delete", FilesDeleteInput]
  | ["files.write", FilesWriteInput]
  | ["files.put_back", FilesPutBackInput];

/** What is in one folder. Every path starts in the site's own folder. */
export async function filesList(site: string, path: string): Promise<FilesListOutput> {
  const run = await invoke<RunView>("operation_run", {
    request: crypto.randomUUID(),
    site,
    operation: "files.list",
    input: { path },
  });
  return run.result as FilesListOutput;
}
/** Shows a file as text. With `agreed`, the user wants to see it although it
 * can hold passwords. */
export async function fileRead(site: string, path: string, agreed: boolean): Promise<FileText> {
  const input = { path };
  const request = crypto.randomUUID();
  if (agreed) return (await change(site, "files.read_private", input, request)) as FileText;
  const operation = "files.read";
  const run = await invoke<RunView>("operation_run", { request, site, operation, input });
  return run.result as FileText;
}
/** What WPKeep replaced or deleted, the newest first. */
export const oldFilesList = (site: string) => invoke<OldFilesView[]>("old_files_list", { site });
/** Changes files. Only call this once the user has agreed to it. */
export const filesChange = (site: string, [operation, input]: FileChange, request: string) =>
  change(site, operation, input, request);
/** The core asks which ones. None if the user chose nothing. */
export const filesChoose = () => invoke<ChosenFileView[]>("files_choose");
export const filesForget = (files: string[]) => invoke<void>("files_forget", { files });
/** Only call this once the user has agreed to it. */
export async function fileUpload(
  site: string,
  file: string,
  input: FilesUploadInput,
  request: string,
) {
  const operation = "files.upload";
  const confirmation = await invoke<string>("operation_confirm", { site, operation, input });
  return invoke<FileSaved>("file_upload", { request, site, file, input, confirmation });
}
/** The core asks where to save it. Answers false if the user chose nothing. */
export const fileDownload = (site: string, path: string, request: string) =>
  invoke<boolean>("file_download", { request, site, path });
export const onTransferProgress = (listener: (now: TransferView) => void) =>
  listen<TransferView>("transfer-progress", ({ payload }) => listener(payload));
export const onFilesDropped = (listener: (files: ChosenFileView[]) => void) =>
  listen<ChosenFileView[]>("files-dropped", ({ payload }) => listener(payload));
/** Files from another program are above the window, or have left it. */
export const onFilesAbove = (listener: (above: boolean) => void) => {
  const events = { "drag-enter": true, "drag-leave": false, "drag-drop": false };
  const listening = Object.entries(events).map(([event, above]) =>
    listen(`tauri://${event}`, () => listener(above)),
  );
  return Promise.all(listening).then((stops) => () => stops.forEach((stop) => stop()));
};
/** What every site last answered. Asks no server. */
export const softwareList = () => invoke<SoftwareView[]>("software_list");
export const operationCancel = (request: string) => invoke<void>("operation_cancel", { request });

/** Installs these updates one after the other, with one backup before. Only call
 * this once the user has agreed to them. */
export const siteUpdatesStart = (site: string, items: UpdateItem[]) =>
  invoke<void>("site_updates_start", { site, items });
export const siteUpdatesList = () => invoke<UpdateRunView[]>("site_updates_list");
/** Answers once they have ended. */
export const siteUpdatesWait = (site: string) =>
  invoke<UpdateRunView>("site_updates_wait", { site });
/** An update that has begun still finishes. */
export const siteUpdatesStop = (site: string) => invoke<void>("site_updates_stop", { site });
export const onSiteUpdatesChanged = (listener: () => void) =>
  listen("update-runs-changed", listener);

/** Which sites WPKeep updates by itself, and which of them need a look. */
export const autoUpdatesOverview = () => invoke<SiteUpdatesView[]>("auto_updates_overview");
/** Without a site, the settings of all sites that have none of their own. */
export const autoUpdatesSettings = (site?: string) =>
  invoke<UpdateSettingsView>("auto_updates_settings", { site });
/** From then on, exactly these sites are updated. Only call this once the user
 * has agreed to them. */
export const autoUpdatesSave = (settings: UpdateSettings, sites: string[]) =>
  invoke<void>("auto_updates_save", { settings, sites });
/** Without settings, the site uses those for all sites. */
export const autoUpdatesSaveSite = (
  site: string,
  settings: UpdateSettings | null,
  covered: boolean,
) => invoke<void>("auto_updates_save_site", { site, settings, covered });
/** After the user has looked at a site that an update may have broken. */
export const autoUpdatesContinue = (site: string) =>
  invoke<void>("auto_updates_continue", { site });
/** The newest first, with the ones that the user started. */
export const autoUpdatesHistory = (site: string) =>
  invoke<UpdateRunView[]>("auto_updates_history", { site });
/** A run ended, or a setting changed. */
export const onAutoUpdatesChanged = (listener: () => void) =>
  listen("auto-updates-changed", listener);

/** Whether each website is up, as far as WPKeep has checked. */
export const uptimeList = () => invoke<UptimeView[]>("uptime_list");
/** Answers once the website was checked. The list then has the result. */
export const uptimeCheck = (site: string) => invoke<void>("uptime_check", { site });
/** Checks a site a few seconds after its code changed. Nothing if it is paused. */
export const uptimeCheckChange = (site: string) =>
  invoke<UptimeView | null>("uptime_check_change", { site });

/** What is wrong with each site that was checked. Asks no server. */
export const healthList = () => invoke<HealthView[]>("health_list");
/** Checks a site. The list then has the result. `operationCancel` stops it. */
export const healthCheck = (site: string, request: string) =>
  invoke<void>("health_check", { site, request });
export const healthIgnore = (site: string, check: Check, ignored: boolean) =>
  invoke<void>("health_ignore", { site, check, ignored });

/** Which of WordPress's own tasks are overdue. Runs none of them. */
export const cronStatus = (site: string) =>
  read<CronStatusOutput>("cron.status", site, crypto.randomUUID());
/** How WPKeep last asked the site to run its tasks. */
export const cronLast = (site: string) => invoke<CronView | null>("cron_last", { site });
/** Runs what is overdue. Only call this once the user has agreed to it. */
export async function cronRun(site: string): Promise<CronView> {
  const operation = "cron.run";
  const confirmation = await invoke<string>("operation_confirm", { site, operation, input: {} });
  return invoke<CronView>("cron_run", { site, confirmation });
}
/** For all live sites, if no site is given. */
export const cronSettings = (site?: string) =>
  invoke<CronSettingsView>("cron_settings", { site });
/** Without settings, the site uses those for all live sites. */
export const cronSettingsSave = (site: string | undefined, settings: CronSettings | null) =>
  invoke<void>("cron_settings_save", { site, settings });
/** What makes the server itself run the tasks. */
export const cronServerLine = (site: string) => invoke<string>("cron_server_line", { site });

/** The newest first. */
export const backupList = (site: string) => invoke<BackupView[]>("backup_list", { site });
/** Starts a backup. The list shows how it goes. */
export const backupStart = (site: string, beforeUpdate = false) =>
  invoke<string>("backup_start", { site, beforeUpdate });
/** Answers once the backup is complete, and fails if it isn't. */
export const backupWait = (backup: string) => invoke<void>("backup_wait", { backup });
export const backupOverview = () => invoke<SiteBackupView[]>("backup_overview");
export const backupCancel = (backup: string) => invoke<void>("backup_cancel", { backup });
export const backupKeep = (backup: string, keep: boolean) =>
  invoke<void>("backup_keep", { backup, keep });
export const backupDelete = (backup: string) => invoke<void>("backup_delete", { backup });
/** Replaces the site with the backup. `name` is the site's name as the user typed it. */
export const backupRestore = (backup: string, name: string) =>
  invoke<void>("backup_restore", { backup, name });
/** The restore that runs, or how the last one ended. */
export const backupRestoreState = (site: string) =>
  invoke<RestoreView | null>("backup_restore_state", { site });
/** Cancels a restore while that is possible, or forgets one that has ended. */
export const backupRestoreStop = (site: string) => invoke<void>("backup_restore_stop", { site });
export const backupShow = (backup: string) => invoke<void>("backup_show", { backup });
/** The core asks where to save it. Answers false if the user chose nothing.
 * `operationCancel` stops it. */
export const backupSaveCopy = (backup: string, request: string) =>
  invoke<boolean>("backup_save_copy", { backup, request });
/** Like `backupSaveCopy`, for a file that the user chooses. */
export const backupOpenFile = (code: string, request: string) =>
  invoke<boolean>("backup_open_file", { code, request });
/** Without a site, those of all sites that have none of their own. */
export const backupSettings = (site?: string) =>
  invoke<BackupSettingsView>("backup_settings", { site });
export const backupSettingsSave = (site: string | undefined, settings: BackupSettings) =>
  invoke<void>("backup_settings_save", { site, settings });
/** The site then uses the settings for all sites. */
export const backupSettingsShare = (site: string) =>
  invoke<void>("backup_settings_share", { site });
/** The core asks which one. Answers false if the user chose nothing. */
export const backupFolderChoose = (site?: string) =>
  invoke<boolean>("backup_folder_choose", { site });
export const backupFolderReset = (site?: string) => invoke<void>("backup_folder_reset", { site });
export const recoveryCode = () => invoke<RecoveryCodeView>("recovery_code");
export const recoveryCodeSaved = () => invoke<void>("recovery_code_saved");
export const recoveryCodeEnter = (code: string) => invoke<void>("recovery_code_enter", { code });
export const recoveryCodeReplace = () => invoke<void>("recovery_code_replace");
export const onBackupsChanged = (listener: () => void) => listen("backups-changed", listener);

/** Also when one was deleted or settings changed, but not for progress. */
export const onBackupEnded = (listener: () => void) => listen("backup-ended", listener);
export const onCronChanged = (listener: () => void) => listen("cron-changed", listener);
export const onUptimeChanged = (listener: () => void) => listen("uptime-changed", listener);

/** A live site is judged differently from a copy, so the sites matter too. */
export const onHealthChanged = async (listener: () => void) => {
  const stops = await Promise.all([listen("health-changed", listener), onSitesChanged(listener)]);
  return () => stops.forEach((stop) => stop());
};

export const claudeStatus = () => invoke<ClaudeView>("claude_status");
/** Takes effect at once. */
export const claudeSave = (isOn: boolean, sites: string[]) =>
  invoke<void>("claude_save", { isOn, sites });
/** The user's own answer to a change that Claude asked for. */
export const claudeDecide = (request: string, isAllowed: boolean) =>
  invoke<void>("claude_decide", { request, isAllowed });
/** Opens the extension in the Claude app. Shares nothing by itself. */
export const claudeConnect = () => invoke<void>("claude_connect");
export const onClaudeAsked = (listener: () => void) => listen("claude-asked", listener);

export const updateCheck = () => invoke<UpdateView | null>("update_check");
/** Restarts WPKeep when it works, so it only ever comes back with an error. */
export const updateInstall = () => invoke<void>("update_install");

export const onSitesChanged = (listener: () => void) => listen("sites-changed", listener);

export const errorCode = (error: unknown): ErrorCode | undefined =>
  (error as ErrorView | undefined)?.code;

/** Commands fail with an `ErrorView`. Anything else means the core is gone. */
export function errorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error && "code" in error) {
    return (error as ErrorView).message;
  }
  return "WPKeep stopped responding. Quit and open it again.";
}
