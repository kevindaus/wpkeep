import { expect, test } from "vitest";

import { type Change, isBigRelease, isReached, plan, type SoftwareChip, steps, wayBack } from "./changes";
import type { ListedSite, Software } from "./search";

const plugin = (name: string, active: boolean) => ({
  file: `${name}/${name}.php`,
  name,
  version: "1.0",
  active,
  update: null,
});
const theme = (folder: string, state: "active" | "parent" | "inactive") => ({
  folder,
  name: folder,
  version: "1.0",
  state,
  update: null,
});
const software = (active: string[], current = "astra"): Software => ({
  info: null,
  plugins: ["a", "b", "c"].map((name) => plugin(name, active.includes(name))),
  themes: ["astra", "divi"].map((name) => theme(name, name === current ? "active" : "inactive")),
  problem: null,
  read_at: "2026-12-29T01:00:00Z",
});
const site: ListedSite = {
  id: "1",
  name: "Bakery",
  url: "https://bakery.example.com",
  environment: "production",
  linked_site: null,
  category: null,
  tags: [],
  found_address: null,
  paused: false,
  status: "registered",
  profiles: [
    {
      id: "p",
      kind: "ssh",
      enabled: true,
      has_credential: true,
      settings: {},
      state: "ok",
      last_error: null,
      problem: null,
      last_checked_at: null,
    },
  ],
  software: software(["a", "c"]),
};
const chip = (kind: "plugin" | "theme", value: string): SoftwareChip => ({
  kind,
  value,
  label: value,
});
const on = (name: string): Change => ({
  verb: "activate",
  target: chip("plugin", `${name}/${name}.php`),
});
const off = (name: string): Change => ({
  verb: "deactivate",
  target: chip("plugin", `${name}/${name}.php`),
});
const everythingOff: Change = { verb: "deactivate", target: "all" };

test("says why a site is left alone", () => {
  const reason = (other: Partial<ListedSite>, change = off("a")) => {
    const result = plan({ ...site, ...other }, change);
    return "skip" in result ? result.skip : undefined;
  };
  expect(reason({})).toBeUndefined();
  expect(reason({ paused: true })).toBe("Paused");
  expect(reason({ profiles: [] })).toBe("No login");
  expect(reason({ status: "action_needed" })).toBe("Needs your attention first");
  expect(reason({ status: "offline" })).toBe("Offline");
  expect(reason({ software: undefined })).toBe("Not read yet");
  expect(reason({}, off("b"))).toBe("Already inactive");
  expect(reason({}, on("a"))).toBe("Already active");
  expect(reason({}, on("gone"))).toBe("Not installed");
  expect(reason({ software: software([]) }, everythingOff)).toBe("No active plugins");
  expect(reason({}, { verb: "activate", target: chip("theme", "astra") })).toBe("Already active");
});

test("asks the core for exactly what the user saw", () => {
  const asked = (change: Change) => {
    const result = plan(site, change);
    return "goal" in result ? steps(result.goal) : [];
  };
  expect(asked(on("b"))).toEqual([["plugins.activate", { files: ["b/b.php"] }]]);
  expect(asked(off("a"))).toEqual([["plugins.deactivate", { files: ["a/a.php"], all: false }]]);
  expect(asked(everythingOff)).toEqual([
    ["plugins.deactivate", { files: ["a/a.php", "c/c.php"], all: true }],
  ]);
  expect(asked({ verb: "activate", target: chip("theme", "divi") })).toEqual([
    ["themes.activate", { folder: "divi", instead_of: "astra" }],
  ]);
});

test("goes back to exactly the plugins that were active", () => {
  const goal = { on: [], off: ["a/a.php", "c/c.php"], all: true };
  const now = software([]);
  expect(isReached(goal, now)).toBe(true);
  expect(wayBack(goal, now, ["a/a.php", "c/c.php"])).toEqual({
    on: ["a/a.php", "c/c.php"],
    off: [],
    all: false,
  });
  // One is still on, and nobody knows what else was.
  expect(isReached(goal, software(["b", "c"]))).toBe(false);
  expect(wayBack(goal, software(["b", "c"]))).toEqual({ on: ["a/a.php"], off: [], all: false });
  // The change also switched another one on.
  expect(wayBack(goal, software(["b"]), ["a/a.php", "c/c.php"])).toMatchObject({
    off: ["b/b.php"],
  });
  expect(wayBack(goal, software(["a", "c"]))).toBeUndefined();

  const theme = { theme: "divi", insteadOf: "astra" };
  expect(wayBack(theme, software([], "divi"))).toEqual({ theme: "astra", insteadOf: "divi" });
  expect(wayBack(theme, software([]))).toBeUndefined();
});

test("updates WordPress to the version that was shown, and knows a big release", () => {
  const change: Change = { verb: "update", target: "wordpress" };
  const info = {
    wordpress_version: "7.0",
    wordpress_update: "7.0.1" as string | null,
    php_version: "8.3",
    php_source: "command_line" as const,
    wordpress_small_update: null,
    wordpress_updates_itself: null,
    multisite: false,
  };
  const planned = (other: Partial<typeof info>) =>
    plan({ ...site, software: { ...software([]), info: { ...info, ...other } } }, change);
  const result = planned({});
  if (!("goal" in result)) throw new Error(result.skip);
  expect(steps(result.goal)).toEqual([["wordpress.update", { from: "7.0", to: "7.0.1" }]]);
  expect(isBigRelease(result.goal)).toBe(false);
  const big = planned({ wordpress_update: "7.1" });
  expect("goal" in big && isBigRelease(big.goal)).toBe(true);
  expect(planned({ wordpress_update: null })).toEqual({ skip: "No update known" });
  expect(planned({ multisite: true })).toEqual({ skip: "A network of several sites" });
  expect(plan(site, change)).toEqual({ skip: "Not read yet" });
});

test("updates everything in one go, but leaves a big release out", () => {
  const change: Change = { verb: "update", target: "everything" };
  const planned = (to: string, update: string | null, small: string | null = null) =>
    plan(
      {
        ...site,
        software: {
          ...software([]),
          plugins: [{ ...plugin("a", true), update }],
          themes: [{ ...theme("divi", "active"), update }],
          info: {
            wordpress_version: "7.0",
            wordpress_update: to,
            php_version: "8.3",
            php_source: "website",
            wordpress_small_update: small,
            wordpress_updates_itself: null,
            multisite: false,
          },
        },
      },
      change,
    );
  const small = planned("7.0.1", "2.0");
  if (!("goal" in small) || !("everything" in small.goal)) throw new Error("no updates");
  expect(small.goal.everything.map(({ kind, name, to }) => [kind, name, to])).toEqual([
    ["plugin", "a/a.php", "2.0"],
    ["theme", "divi", "2.0"],
    ["wordpress", "", "7.0.1"],
  ]);
  const big = planned("7.1", "2.0");
  expect("goal" in big && "everything" in big.goal && big.goal.everything).toHaveLength(2);
  expect("note" in big && big.note).toContain("WordPress 7.1 is a big release and is left out");
  expect(planned("7.1", null)).toEqual({
    skip: "WordPress 7.1 is a big release and is left out",
  });
  // The repair for the release that the site has comes along.
  const both = planned("7.1", null, "7.0.2");
  expect("goal" in both && "everything" in both.goal && both.goal.everything).toMatchObject([
    { kind: "wordpress", from: "7.0", to: "7.0.2" },
  ]);
  expect("note" in both && both.note).toContain("WordPress 7.1 is a big release and is left out");
});
