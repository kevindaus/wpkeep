// The only file that talks to the Rust core. Each function matches one command.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type { AppInfo } from "./generated/AppInfo";
import type { CredentialKind } from "./generated/CredentialKind";
import type { ErrorView } from "./generated/ErrorView";
import type { ProfileView } from "./generated/ProfileView";
import type { RunView } from "./generated/RunView";
import type { SiteForm } from "./generated/SiteForm";
import type { SiteView } from "./generated/SiteView";
import type { SystemInfoOutput } from "./generated/SystemInfoOutput";
import type { UpdateView } from "./generated/UpdateView";
import type { VaultView } from "./generated/VaultView";

export const appInfo = () => invoke<AppInfo>("app_info");

export const vaultStatus = () => invoke<VaultView>("vault_status");
export const vaultUnlock = (passphrase: string) => invoke<void>("vault_unlock", { passphrase });

export const siteList = () => invoke<SiteView[]>("site_list");
export const siteAdd = (details: SiteForm) => invoke<string>("site_add", { details });
export const siteUpdate = (site: string, details: SiteForm) =>
  invoke<void>("site_update", { site, details });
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

export const credentialSet = (profile: string, kind: CredentialKind, secret: string) =>
  invoke<void>("credential_set", { profile, kind, secret });
export const credentialDelete = (profile: string) =>
  invoke<void>("credential_delete", { profile });

export async function systemInfo(site: string, request: string): Promise<SystemInfoOutput> {
  const run = await invoke<RunView>("operation_run", {
    request,
    site,
    operation: "system.info",
    input: {},
  });
  // The core has already checked the answer against this type.
  return run.result as SystemInfoOutput;
}
export const operationCancel = (request: string) => invoke<void>("operation_cancel", { request });

export const updateCheck = () => invoke<UpdateView | null>("update_check");
/** Restarts WPKeep when it works, so it only ever comes back with an error. */
export const updateInstall = () => invoke<void>("update_install");

export const onSitesChanged = (listener: () => void) => listen("sites-changed", listener);

/** Commands fail with an `ErrorView`. Anything else means the core is gone. */
export function errorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error && "code" in error) {
    return (error as ErrorView).message;
  }
  return "WPKeep stopped responding. Quit and open it again.";
}
