// Finds sites. Nothing here talks to a server.
import type { HealthView } from "./generated/HealthView";
import type { Plugin } from "./generated/Plugin";
import type { SiteBackupView } from "./generated/SiteBackupView";
import type { SiteUpdatesView } from "./generated/SiteUpdatesView";
import type { SiteView } from "./generated/SiteView";
import type { SystemInfoOutput } from "./generated/SystemInfoOutput";
import type { Theme } from "./generated/Theme";
import type { UptimeView } from "./generated/UptimeView";
import { needsAttention } from "./words";

/** What a site had when WPKeep last read it. */
export interface Software {
  /** Nothing if an older WPKeep read the site. */
  info: SystemInfoOutput | null;
  plugins: Plugin[];
  themes: Theme[];
  read_at: string;
  /** Why WordPress didn't start, if it didn't. */
  problem: string | null;
}

/** Without `software`, nobody knows what the site has. */
export type ListedSite = SiteView & {
  software?: Software;
  backup?: SiteBackupView;
  /** What WPKeep updates there by itself. */
  updates?: SiteUpdatesView;
  /** Nothing for a site that is paused or wasn't checked yet. */
  uptime?: UptimeView;
  /** Nothing until it was checked once. */
  health?: HealthView;
};

/** What the health check found, without what the user ignores. */
export const findingsOf = ({ health }: Pick<ListedSite, "health">) =>
  health?.findings.filter(({ ignored }) => !ignored) ?? [];
export const healthProblems = (site: Pick<ListedSite, "health">) =>
  findingsOf(site).filter(({ level }) => level === "problem").length;

/** The connection, WordPress or the website itself has a problem, or an update
 * may have caused one. */
export const hasProblem = (site: ListedSite) =>
  needsAttention(site.status) ||
  Boolean(site.software?.problem) ||
  typeof site.updates?.stopped === "string" ||
  site.uptime?.state === "down" ||
  healthProblems(site) > 0;

const PREFIXES = ["plugin", "theme", "tag", "category"] as const;
type Prefix = (typeof PREFIXES)[number];

/** Categories are called groups on the screen. Both words can be typed. */
const shownAs = { plugin: "plugin", theme: "theme", tag: "tag", category: "group" };
const asPrefix = (typed: string) =>
  (typed.toLowerCase() === "group" ? "category" : typed.toLowerCase()) as Prefix;

/** An exact condition, shown as a chip. An empty category means none. */
export type Chip =
  | { kind: "tag" | "category"; value: string }
  /** The value is WordPress's own name, such as `astra`. */
  | { kind: "plugin" | "theme"; value: string; label: string }
  | { kind: "attention" | "health" | "updates" | "no_backup"; value: "" };

export interface Search {
  chips: Chip[];
  text: string;
}

export const everything: Search = { chips: [], text: "" };
export const isEmpty = ({ chips, text }: Search) => chips.length === 0 && text.trim() === "";
export const onlyChip = (chip: Chip): Search => ({ chips: [chip], text: "" });
export const sameChip = (a: Chip, b: Chip) => a.kind === b.kind && a.value === b.value;

export function chipName(chip: Chip): string {
  if (chip.kind === "attention") return "Needs attention";
  if (chip.kind === "health") return "Health";
  if (chip.kind === "updates") return "Updates";
  if (chip.kind === "no_backup") return "Backup due";
  const word = shownAs[chip.kind];
  const kind = word[0]?.toUpperCase() + word.slice(1);
  return `${kind}: ${"label" in chip ? chip.label : chip.value || "none"}`;
}

/** Ignores spaces, hyphens and capitals, so "hidelogin" finds WPS Hide Login. */
const bare = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

/** A plugin or theme, reduced to what a search needs. */
export interface Installed {
  value: string;
  name: string;
  version: string;
  /** Empty when it is active. */
  note: "" | "inactive" | "parent";
}

function installed({ software }: ListedSite, kind: "plugin" | "theme"): Installed[] {
  if (!software) return [];
  if (kind === "plugin") {
    return software.plugins.map(({ file, name, version, active }) => ({
      value: file,
      name,
      version,
      note: active ? "" : "inactive",
    }));
  }
  return software.themes.map(({ folder, name, version, state }) => ({
    value: folder,
    name,
    version,
    note: state === "active" ? "" : state,
  }));
}

/** Matches the name, or the folder in which WordPress keeps it. */
const named = (item: Installed, wanted: string) =>
  bare(item.name).includes(wanted) || bare(item.value.replace(/\/.*|\.php$/, "")).includes(wanted);

type Rule = { kind: Prefix; text: string };
const isSoftware = <T extends { kind: string }>(
  condition: T,
): condition is T & { kind: "plugin" | "theme" } =>
  condition.kind === "plugin" || condition.kind === "theme";

/** Text after a prefix belongs to it, up to the next prefix. */
function parse(text: string): { words: string[]; rules: Rule[] } {
  const [start = "", ...rest] = text.toLowerCase().split(/\b(plugin|theme|tag|category|group)\s*:/);
  const rules: Rule[] = [];
  for (let i = 0; i < rest.length; i += 2) {
    const kind = asPrefix(rest[i] ?? "");
    const wanted = rest[i + 1]?.trim() ?? "";
    if (isSoftware({ kind }) ? bare(wanted) : wanted) rules.push({ kind, text: wanted });
  }
  return { words: start.split(/\s+/).filter(Boolean), rules };
}

/** How many updates WPKeep knows of. A site that it never read has none. */
export function updatesOf({ software }: ListedSite): number {
  if (!software) return 0;
  const items = [...software.plugins, ...software.themes].filter((item) => item.update);
  return items.length + (software.info?.wordpress_update ? 1 : 0);
}

/** A week, and time for a weekly backup to finish. */
const RECENT = 8 * 24 * 60 * 60 * 1000;

/** Not true before WPKeep has looked at the backups. */
export const lacksBackup = ({ backup }: ListedSite) =>
  backup !== undefined &&
  (backup.last_at === null || Date.now() - Date.parse(backup.last_at) > RECENT);

function hasChip(site: ListedSite, chip: Chip): boolean {
  if (chip.kind === "attention") return hasProblem(site);
  if (chip.kind === "health") return findingsOf(site).length > 0;
  if (chip.kind === "updates") return updatesOf(site) > 0;
  if (chip.kind === "no_backup") return lacksBackup(site);
  if (chip.kind === "tag") return site.tags.includes(chip.value);
  if (chip.kind === "category") return (site.category ?? "") === chip.value;
  return installed(site, chip.kind).some((item) => item.value === chip.value);
}

function followsRule(site: ListedSite, { kind, text }: Rule): boolean {
  if (kind === "tag") return site.tags.some((tag) => tag.includes(text));
  if (kind === "category") return (site.category ?? "").toLowerCase().includes(text);
  return installed(site, kind).some((item) => named(item, bare(text)));
}

function hasWord(site: ListedSite, word: string): boolean {
  const all = [site.name, site.url, site.category ?? "", ...site.tags];
  return all.some((part) => part.toLowerCase().includes(word));
}

/** The sites that match every chip, every word and every prefix. */
export function findSites<T extends ListedSite>(sites: T[], { chips, text }: Search): T[] {
  const { words, rules } = parse(text);
  return sites.filter(
    (site) =>
      chips.every((chip) => hasChip(site, chip)) &&
      words.every((word) => hasWord(site, word)) &&
      rules.every((rule) => followsRule(site, rule)),
  );
}

/** Whether the answer depends on what WPKeep has read from the sites. */
export const asksForSoftware = ({ chips, text }: Search) =>
  chips.some(isSoftware) || /\b(plugin|theme)\s*:/i.test(text);

export const asksForHealth = ({ chips }: Search) => chips.some(({ kind }) => kind === "health");

/** The sites that the search is about, whatever they have installed and
 * whatever is wrong with them. */
export function sitesInQuestion(sites: ListedSite[], { chips, text }: Search): ListedSite[] {
  const { words, rules } = parse(text);
  return sites.filter(
    (site) =>
      chips.every((chip) => isSoftware(chip) || chip.kind === "health" || hasChip(site, chip)) &&
      words.every((word) => hasWord(site, word)) &&
      rules.every((rule) => isSoftware(rule) || followsRule(site, rule)),
  );
}

/** The plugins and themes of this site that the search is about. */
export function foundSoftware(site: ListedSite, { chips, text }: Search): Installed[] {
  const found = new Map<string, Installed>();
  const add = (kind: "plugin" | "theme", wanted: (item: Installed) => boolean) => {
    for (const item of installed(site, kind)) {
      if (wanted(item)) found.set(`${kind}:${item.value}`, item);
    }
  };
  for (const chip of chips.filter(isSoftware)) add(chip.kind, (item) => item.value === chip.value);
  for (const rule of parse(text).rules.filter(isSoftware)) {
    add(rule.kind, (item) => named(item, bare(rule.text)));
  }
  return [...found.values()];
}

/** Whether the search is about this tag, so that a card can point it out. */
export function asksForTag({ chips, text }: Search, tag: string): boolean {
  const { words, rules } = parse(text);
  return (
    chips.some((chip) => chip.kind === "tag" && chip.value === tag) ||
    rules.some((rule) => rule.kind === "tag" && tag.includes(rule.text)) ||
    words.some((word) => tag.includes(word))
  );
}

/** How often each label is used. The most used come first. */
export function mostUsed(labels: string[]): [label: string, uses: number][] {
  const uses = new Map<string, number>();
  for (const label of labels) uses.set(label, (uses.get(label) ?? 0) + 1);
  return [...uses].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
}

export interface Suggestion {
  key: string;
  label: string;
  /** The number of sites. A prefix has none. */
  sites?: number;
  /** The search after accepting this. */
  search: Search;
}

/** Every chip of this kind that the site has. */
function chipsOf(site: ListedSite, kind: Prefix): Chip[] {
  if (kind === "tag") return site.tags.map((value) => ({ kind, value }));
  if (kind === "category") return [{ kind, value: site.category ?? "" }];
  return installed(site, kind).map(({ value, name }) => ({ kind, value, label: name }));
}

/** What Tab can complete: the value after a prefix, or the prefix itself. */
export function suggest(sites: ListedSite[], { chips, text }: Search): Suggestion[] {
  const value = /^(.*)\b(plugin|theme|tag|category|group)\s*:\s*([^:]*)$/i.exec(text);
  if (value) {
    const [, before = "", prefix = "", typed = ""] = value;
    const kind = asPrefix(prefix);
    const wanted = bare(typed);
    const name = (chip: Chip) => ("label" in chip ? chip.label : chip.value || "none");
    const fits = (chip: Chip) =>
      isSoftware(chip)
        ? named({ value: chip.value, name: name(chip), version: "", note: "" }, wanted)
        : bare(name(chip)).includes(wanted);
    const starts = (chip: Chip) => Number(bare(name(chip)).startsWith(wanted));

    const found = new Map<string, { chip: Chip; uses: number }>();
    for (const site of findSites(sites, { chips, text: before })) {
      for (const chip of chipsOf(site, kind)) {
        const known = found.get(chip.value);
        if (known) known.uses += 1;
        else if (fits(chip) && !chips.some((other) => sameChip(other, chip))) {
          found.set(chip.value, { chip, uses: 1 });
        }
      }
    }
    return [...found.values()]
      .sort(
        (a, b) =>
          starts(b.chip) - starts(a.chip) ||
          b.uses - a.uses ||
          name(a.chip).localeCompare(name(b.chip)),
      )
      .slice(0, 7)
      .map(({ chip, uses }) => ({
        key: chip.value,
        label: name(chip),
        sites: uses,
        search: { chips: [...chips, chip], text: before.trim() && `${before.trim()} ` },
      }));
  }
  const word = /^(.*\s)?([a-z]{2,})$/i.exec(text);
  if (!word) return [];
  const [, before = "", typed = ""] = word;
  return PREFIXES.filter((prefix) =>
    [prefix, shownAs[prefix]].some((name) => name.startsWith(typed.toLowerCase())),
  ).map((prefix) => ({
    key: prefix,
    label: `${shownAs[prefix]}:`,
    search: { chips, text: `${before}${shownAs[prefix]}: ` },
  }));
}

/** `ssh user@server:port`, typed to add a site on that server. */
export function asLogin(text: string) {
  const match = /^(?:ssh\s+)?([\w.-]+)@([\w.-]+)(?::(\d+))?$/.exec(text.trim());
  return match && { user: match[1] ?? "", host: match[2] ?? "", port: match[3] ?? "22" };
}
export type Login = NonNullable<ReturnType<typeof asLogin>>;
