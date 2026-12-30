// The only file that talks to the Rust core. Each function matches one command.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type { AppInfo } from "./generated/AppInfo";
import type { CredentialKind } from "./generated/CredentialKind";
import type { ErrorView } from "./generated/ErrorView";
import type { HostKeyView } from "./generated/HostKeyView";
import type { LogLineView } from "./generated/LogLineView";
import type { OtherSiteView } from "./generated/OtherSiteView";
import type { Step } from "./changes";
import type { ErrorCode } from "./generated/ErrorCode";
import type { PluginsListOutput } from "./generated/PluginsListOutput";
import type { PluginsSwitchOutput } from "./generated/PluginsSwitchOutput";
import type { ProfileView } from "./generated/ProfileView";
import type { RunView } from "./generated/RunView";
import type { SiteForm } from "./generated/SiteForm";
import type { SiteView } from "./generated/SiteView";
import type { SiteCheckOutput } from "./generated/SiteCheckOutput";
import type { SoftwareView } from "./generated/SoftwareView";
import type { SystemInfoOutput } from "./generated/SystemInfoOutput";
import type { ThemesListOutput } from "./generated/ThemesListOutput";
import type { UpdateView } from "./generated/UpdateView";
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

export const hostKeyOffered = (profile: string) =>
  invoke<HostKeyView | null>("host_key_offered", { profile });
export const hostKeyAccept = (profile: string, fingerprint: string) =>
  invoke<void>("host_key_accept", { profile, fingerprint });
export const identityOffered = (profile: string) =>
  invoke<OtherSiteView | null>("identity_offered", { profile });
export const identityAccept = (profile: string, finding: string) =>
  invoke<void>("identity_accept", { profile, finding });

/** The core has already checked the answer against this type. */
async function read<T>(operation: string, site: string, request: string): Promise<T> {
  const run = await invoke<RunView>("operation_run", { request, site, operation, input: {} });
  return run.result as T;
}
export const systemInfo = (site: string, request: string) =>
  read<SystemInfoOutput>("system.info", site, request);
export async function softwareRead(site: string, request: string): Promise<Software> {
  const { plugins } = await read<PluginsListOutput>("plugins.list", site, request);
  const { themes } = await read<ThemesListOutput>("themes.list", site, request);
  const { problem } = await read<SiteCheckOutput>("site.check", site, request);
  return { plugins, themes, problem, read_at: new Date().toISOString() };
}
/** Runs a change. Only call this once the user has agreed to it. */
export async function siteChange(site: string, [operation, input]: Step) {
  const confirmation = await invoke<string>("operation_confirm", { site, operation, input });
  const request = crypto.randomUUID();
  const run = await invoke<RunView>("operation_run", {
    request,
    site,
    operation,
    input,
    confirmation,
  });
  return run.result as Partial<PluginsSwitchOutput>;
}
/** What every site last answered. Asks no server. */
export const softwareList = () => invoke<SoftwareView[]>("software_list");
export const operationCancel = (request: string) => invoke<void>("operation_cancel", { request });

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
