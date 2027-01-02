import type { BackupSchedule } from "./generated/BackupSchedule";
import type { ConnectionStatus } from "./generated/ConnectionStatus";
import type { Environment } from "./generated/Environment";
import type { ErrorCode } from "./generated/ErrorCode";
import type { ProfileView } from "./generated/ProfileView";
import type { SiteView } from "./generated/SiteView";
import type { VaultView } from "./generated/VaultView";

export const environments: Record<Environment, string> = {
  production: "Production",
  staging: "Staging",
  development: "Development",
};

/** The user has to look at these sites. */
export const needsAttention = (status: ConnectionStatus) =>
  status === "offline" || status === "action_needed";

export const count = (n: number, thing: string) => `${n} ${thing}${n === 1 ? "" : "s"}`;

const units = ["bytes", "KB", "MB", "GB", "TB"];
export function size(bytes: number): string {
  let unit = 0;
  while (bytes >= 1000 && unit < units.length - 1) {
    bytes /= 1000;
    unit += 1;
  }
  const digits = unit > 1 && bytes < 100 ? 1 : 0;
  return `${bytes.toLocaleString(undefined, { maximumFractionDigits: digits })} ${units[unit]}`;
}

export function duration(from: string, to: string): string {
  const seconds = Math.max(1, Math.round((Date.parse(to) - Date.parse(from)) / 1000));
  if (seconds < 60) return count(seconds, "second");
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return count(minutes, "minute");
  const rest = minutes % 60;
  return count(Math.floor(minutes / 60), "hour") + (rest ? ` ${count(rest, "minute")}` : "");
}

export const statuses: Record<ConnectionStatus, string> = {
  registered: "Not connected yet",
  testing: "Connecting",
  ready: "Connected",
  degraded: "Partly connected",
  offline: "Offline",
  action_needed: "Needs your attention",
  paused: "Paused",
};

const kinds: Record<string, string> = { ssh: "SSH", agent: "WPKeep agent", sftp: "SFTP" };
export const kindName = (kind: string) => kinds[kind] ?? kind;

/** Why a connection last failed. The full error is gone after a restart. */
const problems: Partial<Record<ErrorCode, string>> = {
  CONNECT_TIMEOUT: "The server didn't answer in time.",
  CONNECTION_LOST: "The connection was lost.",
  DNS_FAILED: "The server's name couldn't be found.",
  HOST_KEY_UNKNOWN: "The server's identity needs your approval first.",
  HOST_KEY_CHANGED: "The server's identity has changed. Don't continue unless you expected this.",
  TLS_INVALID: "The site's certificate isn't valid.",
  IDENTITY_MISMATCH: "This leads to a different WordPress site than before.",
  AUTH_REJECTED: "The server rejected the saved login.",
  VAULT_LOCKED: "Your password store is locked.",
  VAULT_UNAVAILABLE: "Your password store can't be used.",
  CREDENTIAL_NOT_FOUND: "No login is saved.",
  CREDENTIAL_UNREADABLE: "The saved login can't be unlocked. Enter it again.",
  INVALID_INPUT: "No WordPress site was found with these settings.",
  PERMISSION_DENIED: "This account may not use the site's files.",
  UNSUPPORTED: "This server lacks something WPKeep needs, such as WP-CLI.",
  WORDPRESS_ERROR: "WordPress couldn't start on this site.",
  WP_CLI_FAILED: "WP-CLI couldn't read this site.",
  INVALID_RESPONSE: "The site sent an answer WPKeep doesn't understand.",
  REQUEST_REJECTED: "The agent doesn't accept this computer's key.",
  CLOCK_SKEW: "The clocks of this computer and the server differ too much.",
  NOT_GRANTED: "The agent on this site doesn't allow that.",
  AGENT_INCOMPATIBLE: "The agent and this version of WPKeep don't fit together. Update both.",
  RATE_LIMITED: "The site gets too many requests. Try again in a minute.",
  FILESYSTEM_ERROR: "The server couldn't read or write the site's files.",
  FILE_CHANGED: "Someone else changed the files meanwhile.",
  NO_ADAPTER: "This version of WPKeep can't use this kind of connection.",
};

/** The user hasn't agreed to the site that this agent is on yet. */
export const isUnpaired = ({ kind, settings }: ProfileView) =>
  kind === "agent" && settings.key === undefined;

/** Changes and backups need SSH, because the agent only reads. */
export const hasSsh = ({ profiles }: Pick<SiteView, "profiles">) =>
  profiles.some(
    (profile) => profile.kind === "ssh" && profile.enabled && profile.has_credential,
  );

/** A connection that works with the site's files. */
export const sftpOf = ({ profiles }: Pick<SiteView, "profiles">) =>
  profiles.find(({ kind, enabled, has_credential }) => kind === "sftp" && enabled && has_credential);

/** WPKeep can put the agent there by itself. As root, SFTP only looks. */
export const canUpload = (site: Pick<SiteView, "profiles">) =>
  hasSsh(site) ||
  site.profiles.some(
    ({ kind, enabled, has_credential, settings }) =>
      kind === "sftp" && enabled && has_credential && settings.path && settings.user !== "root",
  );

/** SFTP shows files, and no versions, plugins or themes. */
export const canReadSoftware = ({ profiles }: Pick<SiteView, "profiles">) =>
  profiles.some(
    ({ kind, enabled, has_credential }) => kind !== "sftp" && enabled && has_credential,
  );

export function profileState(profile: ProfileView): string {
  if (!profile.enabled) return "Turned off";
  if (isUnpaired(profile)) return "Not paired yet";
  if (profile.state === "ok") return "Working";
  if (profile.last_error) {
    return profile.problem ?? problems[profile.last_error] ?? "The connection failed.";
  }
  return profile.has_credential ? "Not checked yet" : "Add a login to connect.";
}

/** Ignores the parts that change when a site moves to HTTPS. */
export const sameAddress = (a: string, b: string) => {
  const bare = (address: string) =>
    address.replace(/^https?:\/\//, "").replace(/\/+$/, "").toLowerCase();
  return bare(a) === bare(b);
};

export const vaultProblems: Partial<Record<VaultView, string>> = {
  locked: "Unlock your computer's password store, then try again.",
  absent: "WPKeep can't find your computer's password store, so it can't save credentials.",
};

export const days = [
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
  "Sunday",
] as const;

/** Minutes after midnight, as a time input wants them. */
export const clock = (at: number) =>
  [Math.floor(at / 60), at % 60].map((part) => String(part).padStart(2, "0")).join(":");

/** Such as "every Sunday at 02:00". Nothing if backups only start by hand. */
export function rhythm(schedule: BackupSchedule): string | undefined {
  if (schedule.every === "never") return undefined;
  const day = schedule.every === "day" ? "day" : days[schedule.day];
  return `every ${day} at ${clock(schedule.at)}`;
}

/** How often something happens. */
export const interval = (minutes: number) =>
  minutes === 60 ? "Every hour" : `Every ${count(minutes, "minute")}`;
