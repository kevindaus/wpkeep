// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { AutoUpdates } from "./AutoUpdates";
import { AutoUpdateSettings } from "./AutoUpdateSettings";
import type { SiteUpdatesView } from "./generated/SiteUpdatesView";
import type { UpdateRunView } from "./generated/UpdateRunView";
import type { UpdateSettings } from "./generated/UpdateSettings";
import type { ListedSite } from "./search";

afterEach(async () => {
  cleanup();
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
});

const off: UpdateSettings = {
  plugins: true,
  themes: true,
  wordpress: "small",
  schedule: { every: "never" },
  never: [],
};
const weekly: UpdateSettings = { ...off, schedule: { every: "week", day: 6, at: 120 } };

const site = (id: string, name: string, other: Partial<ListedSite> = {}): ListedSite => ({
  id,
  name,
  url: `https://${id}.example.com`,
  environment: "production",
  linked_site: null,
  category: null,
  tags: [],
  found_address: null,
  paused: false,
  status: "ready",
  profiles: [
    {
      id: `ssh of ${id}`,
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
  software: {
    info: null,
    plugins: [{ file: "shop/shop.php", name: "Shop", version: "1", active: true, update: null }],
    themes: [],
    read_at: "2027-01-02T00:00:00Z",
    problem: null,
  },
  ...other,
});
const bakery = site("a", "Bakery");
const studio = site("b", "Studio", { environment: "staging" });
const agentOnly = site("c", "Gallery", { profiles: [] });

const view = (site: string, other: Partial<SiteUpdatesView> = {}): SiteUpdatesView => ({
  site,
  is_covered: false,
  is_own: false,
  schedule: { every: "never" },
  stopped: null,
  can_put_back: true,
  ...other,
});

type Answers = Record<string, (args: unknown) => unknown>;
function core(answers: Answers = {}) {
  const calls: [string, unknown][] = [];
  const standard: Answers = {
    auto_updates_settings: () => ({ settings: off, is_own: false }),
    auto_updates_overview: () => [view("a"), view("b"), view("c")],
    auto_updates_history: () => [],
    recovery_code: () => ({ code: "AAAA-BBBB", is_saved: true }),
  };
  mockIPC(
    (command, args) => {
      calls.push([command, args]);
      return (answers[command] ?? standard[command])?.(args) ?? null;
    },
    { shouldMockEvents: true },
  );
  const saved = (command: string) =>
    calls.filter(([name]) => name === command).map(([, args]) => args);
  return saved;
}

const click = (role: string, name: string | RegExp) =>
  fireEvent.click(screen.getByRole(role, { name }));

test("updates only the chosen sites, and only after a yes that names them", async () => {
  const saved = core({
    auto_updates_overview: () => [view("a", { can_put_back: false }), view("b"), view("c")],
  });
  render(<AutoUpdateSettings sites={[bakery, studio, agentOnly]} onClose={() => {}} />);
  const main = await screen.findByRole("checkbox", { name: "Install updates automatically" });
  expect(main).toHaveProperty("checked", false);
  fireEvent.click(main);
  // No site is chosen for the user.
  expect(screen.getByRole("button", { name: "Continue" })).toHaveProperty("disabled", true);
  expect(screen.getByRole("checkbox", { name: /^Gallery/ })).toHaveProperty("disabled", true);
  click("checkbox", /^All 2 that/);
  expect(screen.getByText(/^No backup with plugins and themes.*Bakery/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Never update"), {
    target: { value: "plugin shop/shop.php" },
  });
  click("button", "Continue");
  const question = screen.getByRole("group", { name: "Please confirm" });
  expect(question.textContent).toContain("2 sites every Sunday at 02:00");
  expect(question.textContent).toContain("1 of them is live");
  expect(question.textContent).toContain("Bakery, Studio");
  expect(saved("auto_updates_save")).toEqual([]);

  // Another choice needs another yes.
  expect(screen.queryByRole("checkbox")).toBeNull();
  click("button", "Back");
  click("checkbox", /^Studio/);
  click("button", "Continue");
  click("button", "Update automatically");
  await waitFor(() => expect(saved("auto_updates_save")).toHaveLength(1));
  const never = [{ kind: "plugin", name: "shop/shop.php", label: "Shop" }];
  expect(saved("auto_updates_save")).toEqual([{ settings: { ...weekly, never }, sites: ["a"] }]);
});

test("switching off needs no question", async () => {
  const saved = core({
    auto_updates_settings: () => ({ settings: weekly, is_own: false }),
    auto_updates_overview: () => [view("a", { is_covered: true }), view("b")],
  });
  render(<AutoUpdateSettings sites={[bakery, studio]} onClose={() => {}} />);
  const main = await screen.findByRole("checkbox", { name: "Install updates automatically" });
  expect(main).toHaveProperty("checked", true);
  fireEvent.click(main);
  click("button", "Save settings");
  await waitFor(() => expect(saved("auto_updates_save")).toHaveLength(1));
  expect(saved("auto_updates_save")).toEqual([{ settings: off, sites: ["a"] }]);
});

test("asks for the recovery code before the first run can need it", async () => {
  const saved = core({
    auto_updates_settings: () => ({ settings: weekly, is_own: false }),
    auto_updates_overview: () => [view("a", { is_covered: true })],
    recovery_code: () => ({ code: "AAAA-BBBB", is_saved: false }),
  });
  render(<AutoUpdateSettings sites={[bakery]} onClose={() => {}} />);
  await screen.findByRole("checkbox", { name: "Install updates automatically" });
  click("button", "Continue");
  click("button", "Update automatically");
  expect(await screen.findByText(/AAAA-BBBB/)).toBeTruthy();
  expect(saved("auto_updates_save")).toEqual([]);
});

test("one site can have its own settings or follow the others", async () => {
  let shared = off;
  const saved = core({
    auto_updates_settings: () => ({ settings: shared, is_own: false }),
  });
  const show = () =>
    render(<AutoUpdateSettings sites={[bakery]} only={bakery} onClose={() => {}} />);
  const first = show();
  const mode = await screen.findByLabelText("Automatic updates");
  fireEvent.change(mode, { target: { value: "shared" } });
  expect(screen.getByText(/^Automatic updates are off in the settings for all/)).toBeTruthy();
  expect(screen.getByRole("button", { name: "Continue" })).toHaveProperty("disabled", true);
  fireEvent.change(mode, { target: { value: "own" } });
  fireEvent.change(screen.getByLabelText("When"), { target: { value: "day" } });
  click("button", "Continue");
  expect(screen.getByText(/This is a live site/)).toBeTruthy();
  click("button", "Update automatically");
  await waitFor(() => expect(saved("auto_updates_save_site")).toHaveLength(1));
  const daily = { ...off, schedule: { every: "day", at: 120 } };
  expect(saved("auto_updates_save_site")[0]).toEqual({ site: "a", settings: daily, covered: true });

  first.unmount();
  shared = weekly;
  show();
  const again = await screen.findByLabelText("Automatic updates");
  expect(again).toHaveProperty("value", "off");
  fireEvent.change(again, { target: { value: "shared" } });
  click("button", "Continue");
  click("button", "Update automatically");
  await waitFor(() => expect(saved("auto_updates_save_site")).toHaveLength(2));
  expect(saved("auto_updates_save_site")[1]).toEqual({ site: "a", settings: null, covered: true });
});

test("shows how runs went, and waits for the user after a broken site", async () => {
  const item = { kind: "plugin", name: "shop/shop.php", label: "Shop", from: "1", to: "2" } as const;
  const run: UpdateRunView = {
    id: "run-1",
    site: "a",
    by: "schedule",
    started_at: "2027-01-02T02:00:00Z",
    ended_at: "2027-01-02T02:05:00Z",
    stage: "failed",
    items: [
      { ...item, state: "put_back", message: null },
      { ...item, name: "b", label: "Forms", state: "not_started", message: null },
    ],
    problem: "The site has a problem since the update of Shop.",
  };
  const saved = core({
    auto_updates_history: () => [run, { ...run, id: "run-0", stage: "done", items: [], problem: null }],
  });
  const stopped = { is_covered: true, schedule: weekly.schedule, stopped: "Shop broke it." };
  render(<AutoUpdates site={{ ...bakery, updates: view("a", stopped) }} />);
  const history = within(await screen.findByRole("list", { name: "Update history" }));
  expect(history.getByText(/^Ended early, 0 of 2 updates installed/)).toBeTruthy();
  expect(history.getByText(/^Nothing to update/)).toBeTruthy();
  expect(history.getByText(/Shop 1 to 2: Broke the site, old version put back/)).toBeTruthy();
  expect(screen.getByText(/stopped updating this site by itself. Shop broke it/)).toBeTruthy();
  click("button", "I checked the site, go on");
  await waitFor(() => expect(saved("auto_updates_continue")).toEqual([{ site: "a" }]));
});

test("shows a run as it goes, and can stop it", async () => {
  const run: UpdateRunView = {
    id: "run-1",
    site: "a",
    by: "schedule",
    started_at: "2027-01-02T02:00:00Z",
    ended_at: null,
    stage: "backing_up",
    items: [],
    problem: null,
  };
  const saved = core({ auto_updates_history: () => [run] });
  render(<AutoUpdates site={bakery} />);
  expect(await screen.findByText(/^Backing up/)).toBeTruthy();
  click("button", "Stop after this update");
  await waitFor(() => expect(saved("site_updates_stop")).toEqual([{ site: "a" }]));
});
