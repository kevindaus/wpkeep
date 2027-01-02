import { expect, test } from "vitest";

import type { Level } from "./generated/Level";
import {
  asksForSoftware,
  everything,
  findSites,
  foundSoftware,
  type ListedSite,
  mostUsed,
  type Search,
  sitesInQuestion,
  suggest,
} from "./search";

const site = (name: string, category: string | null, tags: string[], more = {}): ListedSite => ({
  id: name,
  name,
  url: `https://${name.toLowerCase()}.example.com`,
  environment: "production",
  linked_site: null,
  category,
  tags,
  found_address: null,
  paused: false,
  status: "ready",
  profiles: [],
  ...more,
});

const sites = [
  site("Bakery", "RunCloud", ["live", "care plan"]),
  site("Shop", "RunCloud", ["staging"], { status: "offline" }),
  site("Studio", "Clients", ["live"], { status: "action_needed" }),
  site("Runner", null, []),
];
const find = (text: string, chips: Search["chips"] = []) =>
  findSites(sites, { text, chips }).map(({ name }) => name);

test("finds part of a name, tag, category or address", () => {
  expect(find("bak")).toEqual(["Bakery"]);
  expect(find("LIVE")).toEqual(["Bakery", "Studio"]);
  expect(find("client")).toEqual(["Studio"]);
  expect(find("shop.example")).toEqual(["Shop"]);
  expect(find("nothing")).toEqual([]);
  expect(find("  ")).toHaveLength(4);
});

test("every word, prefix and chip must match", () => {
  expect(find("runcloud staging")).toEqual(["Shop"]);
  expect(find("tag: care plan")).toEqual(["Bakery"]);
  expect(find("category:run")).toEqual(["Bakery", "Shop"]);
  expect(find("group: run")).toEqual(["Bakery", "Shop"]);
  expect(find("studio category: clients tag: live")).toEqual(["Studio"]);
  // Still being typed.
  expect(find("bak tag:")).toEqual(["Bakery"]);
  expect(find("bak", [{ kind: "tag", value: "live" }])).toEqual(["Bakery"]);
});

test("a chip means exactly that", () => {
  expect(find("", [{ kind: "tag", value: "liv" }])).toEqual([]);
  expect(find("", [{ kind: "category", value: "" }])).toEqual(["Runner"]);
  expect(find("", [{ kind: "attention", value: "" }])).toEqual(["Shop", "Studio"]);
});

test("completes prefixes, and only values of sites that are listed", () => {
  const labels = (text: string, chips: Search["chips"] = []) =>
    suggest(sites, { text, chips }).map(({ label }) => label);
  expect(labels("ta")).toEqual(["tag:"]);
  expect(labels("bakery gro")).toEqual(["group:"]);
  expect(labels("t")).toEqual([]);
  expect(labels("bakery")).toEqual([]);
  expect(labels("tag: ")).toEqual(["live", "care plan", "staging"]);
  expect(labels("tag: a")).toEqual(["care plan", "staging"]);
  expect(labels("tag: ", [{ kind: "category", value: "Clients" }])).toEqual(["live"]);
  expect(labels("tag: ", [{ kind: "tag", value: "live" }])).toEqual(["care plan"]);
  expect(labels("category: no")).toEqual(["none"]);
  expect(labels("tag: xyz")).toEqual([]);
});

test("a completed value becomes a chip and keeps the words before it", () => {
  expect(suggest(sites, { ...everything, text: "bak tag: li" })[0]).toEqual({
    key: "live",
    label: "live",
    sites: 1,
    search: { text: "bak ", chips: [{ kind: "tag", value: "live" }] },
  });
});

test("counts labels", () => {
  expect(mostUsed(["b", "a", "b", "c"])).toEqual([["b", 2], ["a", 1], ["c", 1]]);
});

const plugin = (folder: string, name: string, active = true) => ({
  file: `${folder}/main.php`,
  name,
  version: "1.0",
  active,
  update: null,
});
const read_at = "2026-12-29T01:00:00Z";
const astra = { folder: "astra", name: "Astra", version: "4.8", update: null };
const known = [
  site("One", "RunCloud", ["live"], {
    software: {
      read_at,
      plugins: [plugin("wps-hide-login", "WPS Hide Login"), plugin("wordpress-seo", "Yoast SEO")],
      themes: [{ ...astra, state: "parent" }],
    },
  }),
  site("Two", null, ["live"], {
    software: {
      read_at,
      plugins: [plugin("wordpress-seo", "Yoast SEO", false)],
      themes: [{ ...astra, state: "active" }],
    },
  }),
  site("Three", "RunCloud", []),
];
const names = (search: Partial<Search>) =>
  findSites(known, { ...everything, ...search }).map(({ name }) => name);

test("finds plugins and themes by name or folder, active or not", () => {
  for (const text of ["hidelogin", "Hide Login", "wps-hide"]) {
    expect(names({ text: `plugin: ${text}` })).toEqual(["One"]);
  }
  expect(names({ text: "plugin: wordpress-seo" })).toEqual(["One", "Two"]);
  expect(names({ text: "plugin: main" })).toEqual([]);
  expect(names({ text: "runcloud plugin: yoast theme: astra" })).toEqual(["One"]);
  // Still being typed, or nothing that a name could contain.
  expect(names({ text: "plugin: -" })).toHaveLength(3);
  // A word without a prefix is not about plugins.
  expect(names({ text: "yoast" })).toEqual([]);
});

test("a plugin chip is one plugin, and the card can name it", () => {
  const [first] = suggest(known, { ...everything, text: "plugin: seo" });
  expect(first).toMatchObject({ label: "Yoast SEO", sites: 2 });
  expect(names(first?.search ?? {})).toEqual(["One", "Two"]);
  expect(known.map((site) => foundSoftware(site, first?.search ?? everything))).toEqual([
    [{ value: "wordpress-seo/main.php", name: "Yoast SEO", version: "1.0", note: "" }],
    [{ value: "wordpress-seo/main.php", name: "Yoast SEO", version: "1.0", note: "inactive" }],
    [],
  ]);
  const theme = foundSoftware(known[0] as ListedSite, { ...everything, text: "theme: astra" });
  expect(theme.map(({ note }) => note)).toEqual(["parent"]);
});

test("counts unread sites only where the rest of the search fits", () => {
  const search = { ...everything, text: "runcloud plugin: yoast" };
  expect(asksForSoftware(search)).toBe(true);
  expect(sitesInQuestion(known, search).map(({ name }) => name)).toEqual(["One", "Three"]);
  expect(asksForSoftware({ ...everything, text: "plugins" })).toBe(false);
});

test("only open problems need attention, and the health filter shows advice too", () => {
  const health = (level: Level, ignored: boolean) => ({
    health: { findings: [{ finding: { check: "errors_shown" }, level, ignored }] },
  });
  const all = [
    site("Bad", null, [], health("problem", false)),
    site("Old", null, [], health("advice", false)),
    site("Known", null, [], health("problem", true)),
    site("Unchecked", null, []),
  ];
  const names = (kind: "attention" | "health") =>
    findSites(all, { text: "", chips: [{ kind, value: "" }] }).map(({ name }) => name);
  expect(names("attention")).toEqual(["Bad"]);
  expect(names("health")).toEqual(["Bad", "Old"]);
  const search = { text: "", chips: [{ kind: "health" as const, value: "" as const }] };
  expect(sitesInQuestion(all, search)).toHaveLength(4);
});
