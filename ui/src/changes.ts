// Decides what a change does to each site. Nothing here talks to a server.
import type { PluginsActivateInput } from "./generated/PluginsActivateInput";
import type { PluginsDeactivateInput } from "./generated/PluginsDeactivateInput";
import type { ThemesActivateInput } from "./generated/ThemesActivateInput";
import type { Chip, ListedSite, Software } from "./search";

export type SoftwareChip = Extract<Chip, { kind: "plugin" | "theme" }>;

export type Change =
  | { verb: "activate"; target: SoftwareChip }
  | { verb: "deactivate"; target: SoftwareChip }
  /** Every plugin that is active. */
  | { verb: "deactivate"; target: "all" };

/** What should be true of a site in the end. */
export type Goal =
  | { on: string[]; off: string[]; all: boolean }
  | { theme: string; insteadOf: string };

/** One operation of the core, with its input. */
export type Step =
  | ["plugins.activate", PluginsActivateInput]
  | ["plugins.deactivate", PluginsDeactivateInput]
  | ["themes.activate", ThemesActivateInput];

export type Plan = { goal: Goal; note: string } | { skip: string };

export const activePlugins = ({ plugins }: Pick<Software, "plugins">) =>
  plugins.filter((plugin) => plugin.active).map((plugin) => plugin.file);

const activeTheme = ({ themes }: Software) =>
  themes.find((theme) => theme.state === "active")?.folder;

/** Why nothing can run on the site now. A rejected login is never repeated. */
export function whyNotNow({ paused, status, profiles }: ListedSite): string | undefined {
  if (paused) return "Paused";
  if (!profiles.some((profile) => profile.enabled && profile.has_credential)) return "No login";
  if (status === "action_needed") return "Needs your attention first";
  return undefined;
}

/** What the change does to one site, or why it leaves the site alone. */
export function plan(site: ListedSite, { verb, target }: Change): Plan {
  const reason = whyNotNow(site) ?? (site.status === "offline" ? "Offline" : undefined);
  if (reason) return { skip: reason };
  const { software } = site;
  if (!software) return { skip: "Not read yet" };

  if (target === "all") {
    const off = activePlugins(software);
    if (off.length === 0) return { skip: "No active plugins" };
    const names = software.plugins.filter((plugin) => plugin.active).map((plugin) => plugin.name);
    return { goal: { on: [], off, all: true }, note: names.join(", ") };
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

export function steps(goal: Goal): Step[] {
  if ("theme" in goal) {
    return [["themes.activate", { folder: goal.theme, instead_of: goal.insteadOf }]];
  }
  const { on, off, all } = goal;
  return [
    ...(off.length > 0 ? [["plugins.deactivate", { files: off, all }] satisfies Step] : []),
    ...(on.length > 0 ? [["plugins.activate", { files: on }] satisfies Step] : []),
  ];
}

export function isReached(goal: Goal, software: Software): boolean {
  if ("theme" in goal) return activeTheme(software) === goal.theme;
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
