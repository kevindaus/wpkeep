import { expect, test } from "vitest";

import type { SiteView } from "./generated/SiteView";
import { everything, findSites, mostUsed, type Search, suggest } from "./search";

const site = (name: string, category: string | null, tags: string[], more = {}): SiteView => ({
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
  expect(labels("bakery cat")).toEqual(["category:"]);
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
    label: "live",
    sites: 1,
    search: { text: "bak ", chips: [{ kind: "tag", value: "live" }] },
  });
});

test("counts labels", () => {
  expect(mostUsed(["b", "a", "b", "c"])).toEqual([["b", 2], ["a", 1], ["c", 1]]);
});
