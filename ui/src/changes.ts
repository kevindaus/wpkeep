// Decides what a change does to each site. Nothing here talks to a server.
import type { PluginsActivateInput } from "./generated/PluginsActivateInput";
import type { PluginsDeactivateInput } from "./generated/PluginsDeactivateInput";
import type { ThemesActivateInput } from "./generated/ThemesActivateInput";
import type { UpdateInput } from "./generated/UpdateInput";
import type { UpdateItem } from "./generated/UpdateItem";
import type { WordpressUpdateInput } from "./generated/WordpressUpdateInput";
import type { Chip, ListedSite, Software } from "./search";
import { canReadSoftware, hasSsh } from "./words";

export type SoftwareChip = Extract<Chip, { kind: "plugin" | "theme" }>;

export type Change =
  | { verb: "update" | "activate" | "deactivate"; target: SoftwareChip }
  | { verb: "update"; target: "wordpress" }
  /** All updates that the site has, except a big release of WordPress. */
  | { verb: "update"; target: "everything" }
  /** Every plugin that is active. */
  | { verb: "deactivate"; target: "all" }
  | { verb: "backup"; target: "site" };

/** What should be true of a site in the end. */
export type Goal =
  | { on: string[]; off: string[]; all: boolean }
  | { theme: string; insteadOf: string }
  /** A new backup, and nothing else. */
  | { backup: true }
  | { update: SoftwareChip["kind"]; input: UpdateInput }
  | { wordpress: WordpressUpdateInput }
  | { everything: UpdateItem[] };

/** One operation of the core, with its input. */
export type Step =
  | ["plugins.activate", PluginsActivateInput]
  | ["plugins.deactivate", PluginsDeactivateInput]
  | ["themes.activate", ThemesActivateInput]
  | ["plugins.update" | "themes.update", UpdateInput]
  | ["wordpress.update", WordpressUpdateInput];

export type Plan = { goal: Goal; note: string } | { skip: string };

export const activePlugins = ({ plugins }: Pick<Software, "plugins">) =>
  plugins.filter((plugin) => plugin.active).map((plugin) => plugin.file);

const activeTheme = ({ themes }: Software) =>
  themes.find((theme) => theme.state === "active")?.folder;

/** Why nothing can run on the site now. A rejected login is never repeated. */
export function whyNotNow({ paused, status, profiles }: ListedSite): string | undefined {
  if (paused) return "Paused";
  if (!profiles.some((profile) => profile.enabled && profile.has_credential)) return "No login";
  if (!canReadSoftware({ profiles })) return "Needs SSH or the agent";
  if (status === "action_needed") return "Needs your attention first";
  return undefined;
}

const versionOf = ({ plugins, themes }: Software, kind: SoftwareChip["kind"], name: string) =>
  kind === "plugin"
    ? plugins.find(({ file }) => file === name)
    : themes.find(({ folder }) => folder === name);

/** What the change does to one site, or why it leaves the site alone. */
export function plan(site: ListedSite, { verb, target }: Change): Plan {
  const reason = whyNotNow(site) ?? (site.status === "offline" ? "Offline" : undefined);
  if (reason) return { skip: reason };
  if (!hasSsh(site)) return { skip: "Needs an SSH connection" };
  // A backup reads the site by itself.
  if (target === "site") {
    const last = site.backup?.last_at;
    const note = last ? `Last backup ${new Date(last).toLocaleString()}` : "No backup yet";
    return { goal: { backup: true }, note };
  }
  const { software } = site;
  if (!software) return { skip: "Not read yet" };

  if (target === "all") {
    const off = activePlugins(software);
    if (off.length === 0) return { skip: "No active plugins" };
    const names = software.plugins.filter((plugin) => plugin.active).map((plugin) => plugin.name);
    return { goal: { on: [], off, all: true }, note: names.join(", ") };
  }
  if (target === "everything") {
    const { items, big } = allUpdates(software);
    const left = big && `WordPress ${big} is a big release and is left out`;
    if (software.info?.multisite) return { skip: "A network of several sites" };
    if (items.length === 0) return { skip: left || "No update known" };
    const names = items.map(({ label, from, to }) => `${label} ${from} to ${to}`);
    return { goal: { everything: items }, note: [...names, left].filter(Boolean).join(", ") };
  }
  if (target === "wordpress") {
    const { info } = software;
    if (!info) return { skip: "Not read yet" };
    if (info.multisite) return { skip: "A network of several sites" };
    const { wordpress_version: from, wordpress_update: to } = info;
    if (!to) return { skip: "No update known" };
    return { goal: { wordpress: { from, to } }, note: `${from} to ${to}` };
  }
  if (verb === "update") {
    const item = versionOf(software, target.kind, target.value);
    if (!item) return { skip: "Not installed" };
    if (!item.update) return { skip: "No update known" };
    const input = { name: target.value, from: item.version, to: item.update };
    return {
      goal: { update: target.kind, input },
      note: `${item.version || "Unknown version"} to ${item.update}`,
    };
  }
  if (target.kind === "plugin") {
    const plugin = software.plugins.find(({ file }) => file === target.value);
    if (!plugin) return { skip: "Not installed" };
    const on = verb === "activate";
    if (plugin.active === on) return { skip: on ? "Already active" : "Already inactive" };
    const files = [plugin.file];
    return {
      goal: { on: on ? files : [], off: on ? [] : files, all: false },
      note: `Version ${plugin.version || "not given"}`,
    };
  }
  const theme = software.themes.find(({ folder }) => folder === target.value);
  const current = software.themes.find(({ state }) => state === "active");
  if (!theme) return { skip: "Not installed" };
  if (theme === current) return { skip: "Already active" };
  if (!current) return { skip: "Its current theme is unknown" };
  return {
    goal: { theme: theme.folder, insteadOf: current.folder },
    note: `Instead of ${current.name}`,
  };
}

/** In the order in which they run. `big` is a release that the user has to
 * choose on its own. */
function allUpdates({ info, plugins, themes }: Software) {
  const item = (kind: UpdateItem["kind"], name: string, label: string, from: string, to: string) =>
    ({ kind, name, label, from, to, state: "waiting", message: null }) satisfies UpdateItem;
  const items: UpdateItem[] = [
    ...plugins.flatMap(({ file, name, version, update }) =>
      update ? [item("plugin", file, name, version, update)] : [],
    ),
    ...themes.flatMap(({ folder, name, version, update }) =>
      update ? [item("theme", folder, name, version, update)] : [],
    ),
  ];
  const { wordpress_version: from, wordpress_update: newest, wordpress_small_update } = info ?? {};
  if (!from || !newest) return { items };
  const big = isBigRelease({ wordpress: { from, to: newest } }) ? newest : undefined;
  const to = big ? wordpress_small_update : newest;
  return { items: to ? [...items, item("wordpress", "", "WordPress", from, to)] : items, big };
}

export const updatesWordpress = (goal: Goal) =>
  "wordpress" in goal ||
  ("everything" in goal && goal.everything.some(({ kind }) => kind === "wordpress"));

/** Whether it goes to another release, such as from 7.0 to 7.1. Plugins may not
 * be ready for that. */
export const isBigRelease = (goal: Goal) => {
  if (!("wordpress" in goal)) return false;
  const release = (version: string) => version.split(/[.-]/).slice(0, 2).join(".");
  return release(goal.wordpress.from) !== release(goal.wordpress.to);
};

/** Whether WPKeep makes a backup of the site before the steps. */
export const backsUp = ({ backup }: ListedSite, { verb }: Change) =>
  verb === "backup" || (verb === "update" && backup?.before_update !== false);

export function steps(goal: Goal): Step[] {
  // The core does all of an `everything` by itself.
  if ("backup" in goal || "everything" in goal) return [];
  if ("theme" in goal) {
    return [["themes.activate", { folder: goal.theme, instead_of: goal.insteadOf }]];
  }
  if ("wordpress" in goal) return [["wordpress.update", goal.wordpress]];
  if ("update" in goal) return [[`${goal.update}s.update`, goal.input]];
  const { on, off, all } = goal;
  return [
    ...(off.length > 0 ? [["plugins.deactivate", { files: off, all }] satisfies Step] : []),
    ...(on.length > 0 ? [["plugins.activate", { files: on }] satisfies Step] : []),
  ];
}

export function isReached(goal: Goal, software: Software): boolean {
  if ("backup" in goal || "everything" in goal) return true;
  if ("theme" in goal) return activeTheme(software) === goal.theme;
  if ("wordpress" in goal) return software.info?.wordpress_version === goal.wordpress.to;
  if ("update" in goal) {
    const item = versionOf(software, goal.update, goal.input.name);
    // Some name another version inside than the one they are offered as.
    return item !== undefined && item.version !== goal.input.from;
  }
  const active = activePlugins(software);
  return (
    goal.on.every((file) => active.includes(file)) &&
    !goal.off.some((file) => active.includes(file))
  );
}

/**
 * The way back from what really happened. `before` lists the plugins that were
 * active. Without it, only the plugins that the change was about are known.
 */
export function wayBack(goal: Goal, software: Software, before?: string[]): Goal | undefined {
  // That needs a backup.
  if ("update" in goal || "backup" in goal || "wordpress" in goal || "everything" in goal) return undefined;
  if ("theme" in goal) {
    if (activeTheme(software) !== goal.theme) return undefined;
    return { theme: goal.insteadOf, insteadOf: goal.theme };
  }
  const active = activePlugins(software);
  const installed = software.plugins.map((plugin) => plugin.file);
  const on = (before ?? goal.off).filter(
    (file) => installed.includes(file) && !active.includes(file),
  );
  const off = active.filter((file) => (before ? !before.includes(file) : goal.on.includes(file)));
  return on.length + off.length > 0 ? { on, off, all: false } : undefined;
}
