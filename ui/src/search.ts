// Finds sites. Nothing here talks to a server.
import type { SiteView } from "./generated/SiteView";
import { needsAttention } from "./words";

const PREFIXES = ["tag", "category"] as const;
type Prefix = (typeof PREFIXES)[number];

/** An exact condition, shown as a chip. An empty category means none. */
export type Chip = { kind: Prefix; value: string } | { kind: "attention"; value: "" };

export interface Search {
  chips: Chip[];
  text: string;
}

export const everything: Search = { chips: [], text: "" };
export const isEmpty = ({ chips, text }: Search) => chips.length === 0 && text.trim() === "";
export const onlyChip = (chip: Chip): Search => ({ chips: [chip], text: "" });
export const sameChip = (a: Chip, b: Chip) => a.kind === b.kind && a.value === b.value;

export function chipName({ kind, value }: Chip): string {
  if (kind === "attention") return "Needs attention";
  return `${kind === "tag" ? "Tag" : "Category"}: ${value || "none"}`;
}

/** Text after a prefix belongs to it, up to the next prefix. */
function parse(text: string) {
  const [start = "", ...rest] = text.toLowerCase().split(/\b(tag|category)\s*:/);
  const rules: { kind: Prefix; text: string }[] = [];
  for (let i = 0; i < rest.length; i += 2) {
    const wanted = rest[i + 1]?.trim();
    if (wanted) rules.push({ kind: rest[i] as Prefix, text: wanted });
  }
  return { words: start.split(/\s+/).filter(Boolean), rules };
}

function hasChip(site: SiteView, chip: Chip): boolean {
  if (chip.kind === "attention") return needsAttention(site.status);
  if (chip.kind === "tag") return site.tags.includes(chip.value);
  return (site.category ?? "") === chip.value;
}

/** The sites that match every chip, every word and every prefix. */
export function findSites(sites: SiteView[], { chips, text }: Search): SiteView[] {
  const { words, rules } = parse(text);
  return sites.filter((site) => {
    const category = (site.category ?? "").toLowerCase();
    const all = [site.name.toLowerCase(), site.url.toLowerCase(), category, ...site.tags];
    return (
      chips.every((chip) => hasChip(site, chip)) &&
      words.every((word) => all.some((part) => part.includes(word))) &&
      rules.every(({ kind, text }) =>
        kind === "tag" ? site.tags.some((tag) => tag.includes(text)) : category.includes(text),
      )
    );
  });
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
  label: string;
  /** The number of sites. A prefix has none. */
  sites?: number;
  /** The search after accepting this. */
  search: Search;
}

/** What Tab can complete: the value after a prefix, or the prefix itself. */
export function suggest(sites: SiteView[], { chips, text }: Search): Suggestion[] {
  const value = /^(.*)\b(tag|category)\s*:\s*([^:]*)$/i.exec(text);
  if (value) {
    const [, before = "", prefix = "", typed = ""] = value;
    const kind = prefix.toLowerCase() as Prefix;
    const wanted = typed.trim().toLowerCase();
    const found = findSites(sites, { chips, text: before });
    const labels = found.flatMap((site) => (kind === "tag" ? site.tags : [site.category ?? ""]));
    const name = (label: string) => (label || "none").toLowerCase();
    const starts = (label: string) => Number(name(label).startsWith(wanted));
    return mostUsed(labels)
      .filter(([label]) => name(label).includes(wanted))
      .filter(([label]) => !chips.some((chip) => sameChip(chip, { kind, value: label })))
      .sort(([a], [b]) => starts(b) - starts(a))
      .slice(0, 7)
      .map(([label, uses]) => ({
        label: label || "none",
        sites: uses,
        search: {
          chips: [...chips, { kind, value: label }],
          text: before.trim() && `${before.trim()} `,
        },
      }));
  }
  const word = /^(.*\s)?([a-z]{2,})$/i.exec(text);
  if (!word) return [];
  const [, before = "", typed = ""] = word;
  return PREFIXES.filter((prefix) => prefix.startsWith(typed.toLowerCase())).map((prefix) => ({
    label: `${prefix}:`,
    search: { chips, text: `${before}${prefix}: ` },
  }));
}
