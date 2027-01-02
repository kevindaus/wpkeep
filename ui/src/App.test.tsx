// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import { App } from "./App";
import type { SiteBackupView } from "./generated/SiteBackupView";
import type { SiteView } from "./generated/SiteView";
import type { UptimeView } from "./generated/UptimeView";

afterEach(async () => {
  cleanup();
  // The app stops listening a moment after it closes, and needs the fake core.
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
  localStorage.clear();
});

const site: SiteView = {
  id: "site-1",
  name: "Bakery",
  url: "https://bakery.example.com",
  environment: "production",
  linked_site: null,
  category: null,
  tags: [],
  found_address: null,
  paused: false,
  status: "ready",
  profiles: [
    {
      id: "profile-1",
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
};

type Calls = [string, unknown][];

/** Answers like the core. `answers` replaces single commands. */
function core(answers: Record<string, (args: unknown) => unknown> = {}): Calls {
  const calls: Calls = [];
  const standard: typeof answers = {
    app_info: () => ({
      name: "WPKeep",
      version: "1.2.3",
      connection_kinds: ["ssh", "agent"],
      updates: true,
    }),
    update_check: () => null,
    vault_status: () => "ready",
    site_list: () => [site],
    connection_log: () => [],
    software_list: () => [],
    health_list: () => [],
    backup_list: () => [],
    backup_overview: () => [],
    auto_updates_overview: () => [],
    auto_updates_history: () => [],
    uptime_list: () => [],
    backup_start: (args) => `backup of ${(args as { site: string }).site}`,
    backup_wait: () => null,
    recovery_code: () => ({ code: "AAAA-BBBB", is_saved: true }),
    // Opening a connected site reads it. This one has nothing installed.
    operation_run: () => ({
      result: {
        wordpress_version: "7.0",
        wordpress_update: null,
        php_version: "8.3.6",
        php_source: "website",
        wordpress_small_update: null,
        wordpress_updates_itself: null,
        multisite: false,
        plugins: [],
        themes: [],
        problem: null,
      },
    }),
  };
  mockIPC(
    (command, args) => {
      calls.push([command, args]);
      return (answers[command] ?? standard[command])?.(args);
    },
    { shouldMockEvents: true },
  );
  return calls;
}

/** Starts the app and opens the site above. */
async function openBakery() {
  render(<App />);
  fireEvent.doubleClick(await screen.findByRole("button", { name: /^Bakery/ }));
}

const failWith = (code: string, message: string) => () => {
  throw { code, message, action: null };
};

test("lists each site with its status", async () => {
  core();
  await openBakery();
  const page = screen.getByRole("main", { name: "Bakery" });
  expect(within(page).getByText("Connected")).toBeTruthy();
  expect(within(page).getByText("Working")).toBeTruthy();
  expect(screen.getByText("WPKeep 1.2.3")).toBeTruthy();
});

test("explains why the app could not start", async () => {
  core({ site_list: failWith("STORAGE_FAILED", "WPKeep is already open.") });
  render(<App />);
  expect((await screen.findByRole("alert")).textContent).toBe("WPKeep is already open.");
});

test("adds a site, and keeps the form open when it is refused", async () => {
  let refuse = true;
  const calls = core({
    site_add: () => {
      if (refuse) failWith("INVALID_INPUT", "Enter a full address.")();
      return "site-2";
    },
  });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Add site" }));
  const form = within(screen.getByRole("complementary", { name: "Add a site" }));
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Shop" } });
  fireEvent.change(screen.getByLabelText("Address"), { target: { value: "https://shop.test" } });
  fireEvent.change(screen.getByLabelText("Environment"), { target: { value: "staging" } });
  fireEvent.click(form.getByRole("button", { name: "Add site" }));
  expect(await screen.findByText("Enter a full address.")).toBeTruthy();

  refuse = false;
  fireEvent.click(form.getByRole("button", { name: "Add site" }));
  await waitFor(() => expect(screen.queryByLabelText("Name")).toBeNull());
  expect(calls.filter(([command]) => command === "site_add").pop()?.[1]).toEqual({
    details: {
      name: "Shop",
      url: "https://shop.test",
      environment: "staging",
      linked_site: null,
      category: null,
      tags: [],
    },
  });
});

test("gives a site a group and tags, and suggests the ones in use", async () => {
  const other = { ...site, id: "site-2", name: "Shop", category: "RunCloud", tags: ["live"] };
  const calls = core({ site_list: () => [{ ...site, tags: ["old"] }, other] });
  await openBakery();
  fireEvent.click(screen.getByRole("button", { name: "Change" }));
  fireEvent.click(screen.getByRole("button", { name: "RunCloud" }));
  fireEvent.click(screen.getByRole("button", { name: "Remove tag old" }));
  fireEvent.click(screen.getByRole("button", { name: "Add tag live" }));
  const field = screen.getByLabelText("Tags");
  fireEvent.change(field, { target: { value: " Care  Plan" } });
  fireEvent.keyDown(field, { key: "Enter" });
  expect(screen.getByRole("button", { name: "Remove tag care plan" })).toBeTruthy();
  // A tag that is typed but not added yet is not lost.
  fireEvent.change(field, { target: { value: "vip" } });
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(calls.some(([command]) => command === "site_update")).toBe(true));
  expect(calls.find(([command]) => command === "site_update")?.[1]).toMatchObject({
    site: "site-1",
    details: { category: "RunCloud", tags: ["live", "care plan", "vip"] },
  });
});

test("sets up a key with the password unless the user wants it saved", async () => {
  const calls = core({ site_list: withProfile({ has_credential: false, state: "unverified" }) });
  await openBakery();
  const field = (await screen.findByLabelText("Password for SSH")) as HTMLInputElement;
  expect(field.type).toBe("password");
  fireEvent.change(field, { target: { value: "demo" } });
  fireEvent.click(screen.getByRole("button", { name: "Set up key" }));
  await waitFor(() => expect(screen.queryByLabelText("Password for SSH")).toBeNull());
  expect(calls).toContainEqual([
    "credential_set_up_key",
    { profile: "profile-1", password: "demo" },
  ]);
  expect(calls.some(([command]) => command === "credential_set")).toBe(false);
  // The log shows what WPKeep does on the server.
  expect(screen.getByRole("button", { name: "Hide log" })).toBeTruthy();
});

test("sends a password once and then forgets it", async () => {
  const calls = core();
  await openBakery();
  fireEvent.click(await screen.findByRole("button", { name: "Change login" }));
  fireEvent.click(screen.getByLabelText("Password, saved in WPKeep"));
  const field = screen.getByLabelText("Password for SSH") as HTMLInputElement;
  expect(field.type).toBe("password");
  fireEvent.change(field, { target: { value: "demo" } });
  fireEvent.click(screen.getByRole("button", { name: "Save password" }));
  await waitFor(() => expect(screen.queryByLabelText("Password for SSH")).toBeNull());
  expect(calls).toContainEqual([
    "credential_set",
    { profile: "profile-1", kind: "password", secret: "demo" },
  ]);
  fireEvent.click(screen.getByRole("button", { name: "Change login" }));
  expect((screen.getByLabelText("Password for SSH") as HTMLInputElement).value).toBe("");
});

test("shows why a test failed", async () => {
  core({ profile_test: failWith("AUTH_REJECTED", "The server rejected the password.") });
  await openBakery();
  fireEvent.click(await screen.findByRole("button", { name: "Test SSH" }));
  expect((await screen.findByRole("alert")).textContent).toContain("rejected");
});

test("removes a site only after a second click", async () => {
  const calls = core();
  await openBakery();
  fireEvent.click(await screen.findByRole("button", { name: "Remove site" }));
  expect(calls.some(([command]) => command === "site_remove")).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Remove Bakery" }));
  await waitFor(() => expect(calls).toContainEqual(["site_remove", { site: "site-1" }]));
});

test("cancels the operation that is running", async () => {
  const calls = core({ operation_run: () => new Promise(() => {}) });
  await openBakery();
  fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
  const started = calls.find(([command]) => command === "operation_run")?.[1];
  const { request } = started as { request: string };
  expect(calls).toContainEqual(["operation_cancel", { request }]);
});

test("asks for a new passphrase twice", async () => {
  const calls = core({ vault_status: () => "choose_passphrase" });
  render(<App />);
  const first = await screen.findByLabelText("Passphrase");
  const save = screen.getByRole("button", { name: "Save passphrase" }) as HTMLButtonElement;
  fireEvent.change(first, { target: { value: "a long passphrase" } });
  fireEvent.change(screen.getByLabelText("Repeat the passphrase"), { target: { value: "other" } });
  expect(save.disabled).toBe(true);
  fireEvent.change(screen.getByLabelText("Repeat the passphrase"), {
    target: { value: "a long passphrase" },
  });
  fireEvent.click(save);
  await waitFor(() =>
    expect(calls).toContainEqual(["vault_unlock", { passphrase: "a long passphrase" }]),
  );
});

const update = { version: "1.3.0", notes: "<b>Faster</b> connections" };

test("offers an update and installs it only when asked", async () => {
  const calls = core({ update_check: () => update, update_install: () => new Promise(() => {}) });
  render(<App />);
  expect(await screen.findByText("WPKeep 1.3.0 is available")).toBeTruthy();
  // Release notes are not signed, so they must never become part of the page.
  expect(screen.getByText("<b>Faster</b> connections")).toBeTruthy();
  expect(calls.some(([command]) => command === "update_install")).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Update and restart" }));
  await waitFor(() => expect(calls.some(([command]) => command === "update_install")).toBe(true));
});

test("keeps the update on offer when installing it fails", async () => {
  core({
    update_check: () => update,
    update_install: failWith("UPDATE_FAILED", "WPKeep could not download the update."),
  });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Update and restart" }));
  expect((await screen.findByRole("alert")).textContent).toContain("could not download");
  expect(screen.getByRole("button", { name: "Update and restart" })).toBeTruthy();
});

test("mentions a failed check only when the user asked for it", async () => {
  core({ update_check: failWith("UPDATE_FAILED", "WPKeep could not check for updates.") });
  render(<App />);
  const button = await screen.findByRole("button", { name: "Check for updates" });
  await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(button);
  expect((await screen.findByRole("alert")).textContent).toContain("could not check");
});

test("looks for updates again every four hours", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  try {
    const calls = core();
    const checks = () => calls.filter(([command]) => command === "update_check").length;
    render(<App />);
    await vi.waitFor(() => expect(checks()).toBe(1));
    vi.advanceTimersByTime(4 * 60 * 60 * 1000);
    await vi.waitFor(() => expect(checks()).toBe(2));
  } finally {
    vi.useRealTimers();
  }
});

test("offers an update even when the app could not start", async () => {
  core({
    site_list: failWith("STORAGE_FAILED", "WPKeep couldn't read its own data."),
    update_check: () => update,
  });
  render(<App />);
  expect(await screen.findByRole("button", { name: "Update and restart" })).toBeTruthy();
});

/** The site above, with changes to its connection. */
const withProfile = (change: Partial<SiteView["profiles"][0]>, siteChange = {}) => () => [
  { ...site, ...siteChange, profiles: [{ ...site.profiles[0], ...change }] },
];

test("adds an SSH connection and keeps the form when a setting is refused", async () => {
  let refuse = true;
  const calls = core({
    site_list: () => [{ ...site, profiles: [] }],
    profile_add: () => {
      if (refuse) failWith("INVALID_INPUT", "Enter the site's folder.")();
      return "profile-2";
    },
  });
  await openBakery();
  fireEvent.click(await screen.findByRole("button", { name: "Add SSH" }));
  const fill = (label: string, value: string) =>
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  fill("Server", "ssh.example.com");
  fill("User name", "bakery");
  fill("WordPress folder, if you know it", "www");
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Enter the site's folder.")).toBeTruthy();

  refuse = false;
  fill("WordPress folder, if you know it", "/srv/www");
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await waitFor(() => expect(screen.queryByLabelText("Server")).toBeNull());
  expect(calls.filter(([command]) => command === "profile_add").pop()?.[1]).toEqual({
    site: "site-1",
    kind: "ssh",
    settings: { host: "ssh.example.com", port: "22", user: "bakery", path: "/srv/www", wp_cli: "" },
  });
});

test("asks for a login at once, and the core picks the key file", async () => {
  let chosen = false;
  const calls = core({
    site_list: withProfile({ has_credential: false, state: "unverified" }),
    credential_import_key: () => chosen,
  });
  await openBakery();
  fireEvent.click(await screen.findByLabelText("Private key file"));
  const passphrase = screen.getByLabelText(/Passphrase of the key/) as HTMLInputElement;
  fireEvent.change(passphrase, { target: { value: "open" } });
  const choose = screen.getByRole("button", { name: "Choose key file…" }) as HTMLButtonElement;
  fireEvent.click(choose);
  await waitFor(() => expect(choose.disabled).toBe(false));
  // Closing the file window changes nothing.
  expect(passphrase.value).toBe("open");

  chosen = true;
  fireEvent.click(choose);
  await waitFor(() => expect(screen.queryByLabelText(/Passphrase of the key/)).toBeNull());
  expect(calls).toContainEqual([
    "credential_import_key",
    { profile: "profile-1", passphrase: "open" },
  ]);
});

const offered = {
  server: "ssh.example.com port 22",
  algorithm: "ssh-ed25519",
  fingerprint: "SHA256:new",
  known_fingerprint: null as string | null,
};

test("connects to a new server only after the user accepts its fingerprint", async () => {
  const calls = core({
    site_list: withProfile({ state: "action_needed", last_error: "HOST_KEY_UNKNOWN" }),
    host_key_offered: () => offered,
  });
  await openBakery();
  expect(await screen.findByText("SHA256:new")).toBeTruthy();
  expect(calls.some(([command]) => command === "host_key_accept")).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "It matches, connect" }));
  await waitFor(() =>
    expect(calls).toContainEqual([
      "host_key_accept",
      { profile: "profile-1", fingerprint: "SHA256:new" },
    ]),
  );
});

test("shows both fingerprints when a server has changed", async () => {
  core({
    site_list: withProfile({ state: "action_needed", last_error: "HOST_KEY_CHANGED" }),
    host_key_offered: () => ({ ...offered, known_fingerprint: "SHA256:old" }),
  });
  await openBakery();
  expect(await screen.findByText("SHA256:old")).toBeTruthy();
  expect(screen.getByText("SHA256:new")).toBeTruthy();
  expect(screen.getByText(/Someone may be posing as/)).toBeTruthy();
});

test("shows which site answers before accepting it", async () => {
  const calls = core({
    site_list: withProfile({ state: "action_needed", last_error: "IDENTITY_MISMATCH" }),
    identity_offered: () => ({
      finding: "finding-1",
      known_address: "https://bakery.example.com",
      found_address: "https://other.example.com",
    }),
  });
  await openBakery();
  expect(await screen.findByText("https://other.example.com")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "This is the right site" }));
  await waitFor(() =>
    expect(calls).toContainEqual([
      "identity_accept",
      { profile: "profile-1", finding: "finding-1" },
    ]),
  );
});

test("shows the exact problem, and a site with another address", async () => {
  core({
    site_list: withProfile(
      { state: "action_needed", last_error: "UNSUPPORTED", problem: "WP-CLI is too old." },
      { found_address: "https://shop.example.com" },
    ),
  });
  await openBakery();
  expect(await screen.findByText("WP-CLI is too old.")).toBeTruthy();
  expect(screen.getByText(/its address is https:\/\/shop.example.com/)).toBeTruthy();
});

test("shows versions, plugins and themes as plain text as soon as a site opens", async () => {
  let sites: SiteView[] = [{ ...site, status: "testing" }];
  const calls = core({
    site_list: () => sites,
    software_list: () => [
      { ...lists("site-1"), info: null, problem: null },
    ],
    operation_run: (args) => {
      const { operation } = args as { operation: string };
      const result =
        operation === "system.info"
          ? {
              wordpress_version: "7.0",
              wordpress_update: "7.1",
              php_version: "8.3.6",
              php_source: "command_line",
              wordpress_small_update: null,
              wordpress_updates_itself: null,
              multisite: false,
            }
          : operation === "plugins.list"
            ? {
                plugins: [
                  { file: "0/0.php", name: "Zero", version: "1", active: false, update: null },
                  { file: "a/a.php", name: "<b>A</b>", version: "", active: true, update: "2.0" },
                ],
              }
            : {
                themes: [
                  { folder: "t", name: "<i>T</i>", version: "3", state: "parent", update: null },
                ],
              };
      return { adapter: "ssh", attempts: 1, result };
    },
  });
  await openBakery();
  // What was read last time shows while the site still connects.
  expect(await screen.findByRole("row", { name: /Yoast SEO/ })).toBeTruthy();
  expect(screen.getByText(/^WPKeep read this on/)).toBeTruthy();
  expect(calls.some(([command]) => command === "operation_run")).toBe(false);

  sites = [site];
  await emit("sites-changed");
  const row = await screen.findByRole("row", { name: /<b>A<\/b>/ });
  expect(within(row).getByText("2.0 available")).toBeTruthy();
  expect(within(row).getByText("Active")).toBeTruthy();
  // The plugin with an update comes before the one without.
  expect(screen.getAllByRole("row")[1]).toBe(row);
  expect(screen.getByText(/PHP 8.3.6 \(command line/)).toBeTruthy();
  const theme = screen.getByRole("row", { name: /<i>T<\/i>/ });
  expect(within(theme).getByText("Needed by the active theme")).toBeTruthy();
  const figure = (name: string) => screen.getByRole("region", { name }).textContent;
  expect(figure("WordPress")).toBe("WordPress7.07.1 available");
  expect(figure("Plugins")).toBe("Plugins2 installed1 update available");
  expect(figure("Themes")).toBe("Themes1 installedNo updates known");

  // Another tab in front, or a second look, doesn't read the site again.
  const reads = () =>
    calls.filter(
      ([command, args]) =>
        command === "operation_run" &&
        (args as { operation: string }).operation !== "cron.status",
    ).length;
  const before = reads();
  fireEvent.click(screen.getByRole("button", { name: "Sites" }));
  fireEvent.click(screen.getAllByRole("button", { name: /^Bakery/ })[0]!);
  expect(reads()).toBe(before);
  fireEvent.click(screen.getByRole("button", { name: "Read again" }));
  await waitFor(() => expect(reads()).toBe(before * 2));

  // The lists stay when the connection breaks, with the time they were read.
  sites = [{ ...site, status: "action_needed" }];
  await emit("sites-changed");
  await waitFor(() =>
    expect(within(screen.getByRole("main", { name: "Bakery" })).getByText("Needs your attention")).toBeTruthy(),
  );
  expect(screen.getByRole("row", { name: /<b>A<\/b>/ })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Read again" }).hasAttribute("disabled")).toBe(true);
  Element.prototype.scrollIntoView = () => {};
  fireEvent.click(screen.getByRole("button", { name: "Show why" }));
  expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Connection" }));
});

test("keeps the last lists when reading a site again fails", async () => {
  core({
    software_list: () => [{ ...lists("site-1"), info: null, problem: null }],
    operation_run: failWith("CONNECT_TIMEOUT", "The server didn't answer in time."),
  });
  await openBakery();
  expect((await screen.findByRole("alert")).textContent).toBe("The server didn't answer in time.");
  expect(screen.getByRole("row", { name: /Yoast SEO/ })).toBeTruthy();
});

test("shows the steps of connecting while they happen", async () => {
  let lines = [{ at: "2026-12-30T01:00:00Z", kind: "step", text: "Logged in." }];
  core({ connection_log: () => lines });
  await openBakery();
  fireEvent.click(await screen.findByRole("button", { name: "Test SSH" }));
  const log = await screen.findByRole("log", { name: "Connection log for SSH" });
  expect(within(log).getByText(/Logged in\./)).toBeTruthy();

  lines = [...lines, { at: "2026-12-30T01:00:01Z", kind: "failed", text: "<b>PHP</b> stopped." }];
  await emit("sites-changed");
  expect(await within(log).findByText(/<b>PHP<\/b> stopped\./)).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "Hide log" }));
  expect(screen.queryByRole("log")).toBeNull();
});

const shop = { ...site, id: "site-2", name: "Shop", category: "RunCloud", tags: ["live"] };
const studio = { ...site, id: "site-3", name: "Studio", tags: ["live", "old"] };
const three = () => [{ ...site, category: "RunCloud" }, shop, studio];
const listed = () =>
  within(screen.getByRole("list", { name: "Found sites" }))
    .queryAllByRole("listitem")
    .map((card) => card.getAttribute("aria-label"));

test("searches with Tab and chips, and leaves Tab alone otherwise", async () => {
  core({ site_list: three });
  render(<App />);
  const box = (await screen.findByRole("combobox", { name: "Find a site" })) as HTMLInputElement;
  const type = (value: string) => fireEvent.change(box, { target: { value } });
  // fireEvent returns false when the app used the key.
  const tab = () => !fireEvent.keyDown(box, { key: "Tab" });

  type("gro");
  expect(tab()).toBe(true);
  expect(box.value).toBe("group: ");
  fireEvent.keyDown(box, { key: "ArrowDown" });
  expect(screen.getByRole("option", { selected: true }).textContent).toContain("none");
  fireEvent.keyDown(box, { key: "ArrowUp" });
  expect(tab()).toBe(true);
  expect(box.value).toBe("");
  expect(screen.getByRole("button", { name: "Remove Group: RunCloud" })).toBeTruthy();
  expect(listed()).toEqual(["Bakery", "Shop"]);
  expect(tab()).toBe(false);

  type("sho");
  expect(listed()).toEqual(["Shop"]);
  type("");
  fireEvent.keyDown(box, { key: "Backspace" });
  expect(listed()).toEqual(["Bakery", "Shop", "Studio"]);
});

test("a new search clears the selection", async () => {
  core({ site_list: three });
  render(<App />);
  expect(await screen.findByRole("list", { name: "Found sites" })).toBeTruthy();
  expect(screen.queryByRole("checkbox", { name: /^Select all/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: /^live 2/ }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Select all 2" }));
  expect(screen.getByText("2 selected")).toBeTruthy();
  fireEvent.click(screen.getByRole("checkbox", { name: "Select Shop" }));
  expect(screen.getByText("1 selected")).toBeTruthy();
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "s" } });
  expect(screen.queryByText(/^\d+ selected$/)).toBeNull();

  // A form for one selection never comes back for another.
  fireEvent.click(screen.getByRole("checkbox", { name: "Select Shop" }));
  fireEvent.click(screen.getByRole("button", { name: "Tags and group" }));
  expect(screen.getByRole("button", { name: "Save on 1 site" })).toBeTruthy();
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "st" } });
  fireEvent.click(screen.getByRole("checkbox", { name: "Select Studio" }));
  expect(screen.queryByRole("button", { name: /^Save on/ })).toBeNull();
});

test("labels the selected sites and keeps the rest of their details", async () => {
  const calls = core({ site_list: three });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^live 2/ }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Select all 2" }));
  fireEvent.click(screen.getByRole("button", { name: "Tags and group" }));
  const save = screen.getByRole("button", { name: "Save on 2 sites" }) as HTMLButtonElement;
  expect(save.disabled).toBe(true);
  fireEvent.change(screen.getByLabelText("Tags"), { target: { value: "VIP" } });
  fireEvent.click(save);
  await waitFor(() => expect(screen.queryByLabelText("Tags")).toBeNull());
  const { url, environment } = site;
  const same = { url, environment, linked_site: null };
  expect(calls.filter(([command]) => command === "site_update").map(([, args]) => args)).toEqual([
    {
      site: "site-2",
      details: { ...same, name: "Shop", category: "RunCloud", tags: ["live", "vip"] },
    },
    {
      site: "site-3",
      details: { ...same, name: "Studio", category: null, tags: ["live", "old", "vip"] },
    },
  ]);
});

test("restores tabs without connecting, and connects a site that is opened", async () => {
  const waiting = () => three().map((site) => ({ ...site, status: "registered" }));
  const calls = core({ site_list: waiting });
  const connected = () => calls.filter(([command]) => command === "site_connect").length;
  const { unmount } = render(<App />);
  const card = await screen.findByRole("button", { name: /^Bakery/ });
  // One click only shows the details.
  fireEvent.click(card);
  expect(connected()).toBe(0);
  fireEvent.keyDown(card, { key: "Enter" });
  await waitFor(() => expect(connected()).toBe(1));
  unmount();

  render(<App />);
  expect(await screen.findByRole("main", { name: "Bakery" })).toBeTruthy();
  expect(connected()).toBe(1);
  fireEvent.click(screen.getByRole("button", { name: "Connect" }));
  await waitFor(() => expect(connected()).toBe(2));

  fireEvent.click(screen.getByRole("button", { name: "Close Bakery" }));
  expect(screen.getByRole("main", { name: "Sites" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Close Bakery" })).toBeNull();
});

test("keeps running and keeps its results while another tab is in front", async () => {
  let answer = (_: unknown) => {};
  core({ site_list: three, profile_test: () => new Promise((resolve) => (answer = resolve)) });
  await openBakery();
  fireEvent.click(screen.getByRole("button", { name: "Test SSH" }));
  fireEvent.click(screen.getByRole("button", { name: "Sites" }));
  expect(screen.queryByRole("main", { name: "Bakery" })).toBeNull();
  const tabs = within(screen.getByRole("navigation", { name: "Open sites" }));
  fireEvent.click(tabs.getByRole("button", { name: "Bakery" }));
  expect(screen.getByRole("button", { name: "Test SSH" }).textContent).toBe("Working…");
  answer(null);
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Test SSH" }).textContent).toBe("Test"),
  );
  expect(screen.getByRole("button", { name: "Hide log" })).toBeTruthy();
});

test("lists 170 sites", async () => {
  const many = Array.from({ length: 170 }, (_, n) => ({ ...site, id: `${n}`, name: `Site ${n}` }));
  core({ site_list: () => many });
  render(<App />);
  await screen.findByRole("list", { name: "Found sites" });
  expect(listed()).toHaveLength(170);
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "site 16" } });
  expect(listed()).toHaveLength(12);
});

const yoast = { file: "wordpress-seo/wp-seo.php", name: "Yoast SEO", version: "24.1" };
const lists = (site: string) => ({
  site,
  plugins: [{ ...yoast, active: false, update: null }],
  themes: [],
  read_at: "2026-12-29T01:00:00Z",
});

test("finds a plugin in the saved lists, and says which sites are missing", async () => {
  const calls = core({ site_list: three, software_list: () => [lists("site-1")] });
  render(<App />);
  const box = (await screen.findByRole("combobox")) as HTMLInputElement;
  fireEvent.change(box, { target: { value: "plugin: yoast" } });
  expect(listed()).toEqual(["Bakery"]);
  expect(screen.getByText("Inactive: Yoast SEO 24.1")).toBeTruthy();
  expect(screen.getByText(/^2 sites can't be searched yet/)).toBeTruthy();
  fireEvent.keyDown(box, { key: "Tab" });
  expect(screen.getByRole("button", { name: "Remove Plugin: Yoast SEO" })).toBeTruthy();
  expect(listed()).toEqual(["Bakery"]);
  expect(calls.some(([command]) => command === "operation_run")).toBe(false);
});

test("reads the missing sites a few at a time, and keeps going after a failure", async () => {
  const many = Array.from({ length: 5 }, (_, n) => ({ ...site, id: `${n}`, name: `Site ${n}` }));
  const paused = { ...site, id: "p", name: "Paused", paused: true };
  let running = 0;
  let most = 0;
  core({
    site_list: () => [...many, paused],
    operation_run: async (args) => {
      const { site, operation } = args as { site: string; operation: string };
      most = Math.max(most, ++running);
      await new Promise((resolve) => setTimeout(resolve));
      running -= 1;
      if (site === "1") failWith("CONNECT_TIMEOUT", "The server didn't answer.")();
      const { plugins, themes } = lists(site);
      return { result: operation === "plugins.list" ? { plugins } : { themes } };
    },
  });
  render(<App />);
  fireEvent.change(await screen.findByRole("combobox"), { target: { value: "plugin: yoast" } });
  expect(screen.getByText(/1 of them can't be read now/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Read 5 sites" }));
  expect(await screen.findByText("1 site couldn't be read")).toBeTruthy();
  expect(screen.getByText("The server didn't answer.")).toBeTruthy();
  await waitFor(() => expect(listed()).toEqual(["Site 0", "Site 2", "Site 3", "Site 4"]));
  expect(most).toBe(3);
  expect(await screen.findByRole("button", { name: "Read 1 site" })).toBeTruthy();
});

test("stops reading at once", async () => {
  const many = Array.from({ length: 5 }, (_, n) => ({ ...site, id: `${n}`, name: `Site ${n}` }));
  const waiting = new Map<string, (error: unknown) => void>();
  const calls = core({
    site_list: () => many,
    operation_run: (args) =>
      new Promise((_, reject) => waiting.set((args as { request: string }).request, reject)),
    operation_cancel: (args) =>
      waiting.get((args as { request: string }).request)?.({ code: "CANCELLED", message: "" }),
  });
  render(<App />);
  fireEvent.change(await screen.findByRole("combobox"), { target: { value: "theme: a" } });
  fireEvent.click(screen.getByRole("button", { name: "Read 5 sites" }));
  await waitFor(() => expect(waiting.size).toBe(3));
  fireEvent.click(screen.getByRole("button", { name: "Stop" }));
  expect(await screen.findByRole("button", { name: "Read 5 sites" })).toBeTruthy();
  expect(calls.filter(([command]) => command === "operation_cancel")).toHaveLength(3);
  expect(waiting.size).toBe(3);
  expect(screen.queryByText(/couldn't be read/)).toBeNull();
});

/** Sites with plugins that can be switched. Answers like the core would. */
function switchable(names: string[], interfere: (site: string) => void | Promise<void> = () => {}) {
  const active = new Map(names.map((name) => [name, new Set([yoast.file, "b/b.php"])]));
  const broken = new Set<string>();
  const software = (name: string) => ({
    ...lists(name),
    plugins: [
      { ...yoast, active: active.get(name)?.has(yoast.file), update: null },
      { file: "b/b.php", name: "B", version: "2", active: active.get(name)?.has("b/b.php") },
    ],
    problem: broken.has(name) ? "WordPress couldn't start on this site." : null,
  });
  const calls = core({
    site_list: () => names.map((name) => ({ ...site, id: name, name })),
    software_list: () => names.map(software),
    operation_confirm: () => "token",
    operation_run: async (args) => {
      const { site, operation, input, confirmation } = args as {
        site: string;
        operation: string;
        input: { files: string[] };
        confirmation?: string;
      };
      if (!operation.endsWith("activate")) return { result: software(site) };
      expect(confirmation).toBe("token");
      const before = [...(active.get(site) ?? [])];
      await interfere(site);
      for (const file of input.files) {
        if (operation === "plugins.activate") active.get(site)?.add(file);
        else active.get(site)?.delete(file);
      }
      return { result: { before } };
    },
  });
  const changes = () =>
    calls.flatMap(([command, args]) => {
      const { site, operation, input } = args as Record<string, unknown>;
      return command === "operation_run" && String(operation).endsWith("activate")
        ? [[site, operation, input]]
        : [];
    });
  return { active, broken, changes };
}

async function selectAll(search: string) {
  render(<App />);
  const box = await screen.findByRole("combobox");
  fireEvent.change(box, { target: { value: search } });
  if (search.includes(":")) fireEvent.keyDown(box, { key: "Tab" });
  fireEvent.click(await screen.findByRole("checkbox", { name: /^Select all/ }));
}
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const results = () =>
  within(screen.getByRole("list", { name: "Results" }))
    .getAllByRole("listitem")
    .map((item) => item.textContent);

test("changes nothing before the user agrees, and then goes back exactly", async () => {
  const { active, changes } = switchable(["Shop", "Studio"]);
  active.get("Studio")?.delete(yoast.file);
  await selectAll("plugin: yoast");
  expect(screen.getByRole("button", { name: "Activate (1)" })).toBeTruthy();
  click("Deactivate (1)");
  const skipped = screen.getByRole("list", { name: "Skipped sites" });
  expect(skipped.textContent).toBe("StudioAlready inactive");
  expect(screen.getByText("1 site will change, 1 of them live.")).toBeTruthy();
  click("Cancel");
  expect(changes()).toEqual([]);

  click("Deactivate all plugins (2)");
  click("Deactivate on 2 sites");
  expect(await screen.findByText("Deactivated all plugins on 2 sites")).toBeTruthy();
  expect(changes()).toEqual([
    ["Shop", "plugins.deactivate", { files: [yoast.file, "b/b.php"], all: true }],
    ["Studio", "plugins.deactivate", { files: ["b/b.php"], all: true }],
  ]);
  click("Put back as before");
  expect(await screen.findByText("Put back as before on 2 sites")).toBeTruthy();
  expect(changes().slice(2)).toEqual([
    ["Shop", "plugins.activate", { files: [yoast.file, "b/b.php"] }],
    ["Studio", "plugins.activate", { files: ["b/b.php"] }],
  ]);
  expect(screen.queryByRole("button", { name: "Put back as before" })).toBeNull();
});

test("needs an exact plugin, but can always switch all of them off", async () => {
  switchable(["Shop"]);
  await selectAll("shop");
  expect(screen.queryByRole("button", { name: /^Activate/ })).toBeNull();
  expect(screen.getByRole("button", { name: "Deactivate all plugins (1)" })).toBeTruthy();
});

test("tells the truth about each site", async () => {
  const { active, broken } = switchable(["Broken", "Lost", "Never", "Refused"], (site) => {
    if (site === "Broken") broken.add(site);
    if (site === "Lost") {
      // It worked, although the answer never came.
      active.get(site)?.delete(yoast.file);
      failWith("OUTCOME_UNKNOWN", "Lost contact.")();
    }
    if (site === "Never") failWith("OUTCOME_UNKNOWN", "Lost contact.")();
    if (site === "Refused") failWith("WORDPRESS_ERROR", "WordPress refused.")();
  });
  await selectAll("plugin: yoast");
  click("Deactivate (4)");
  click("Deactivate on 4 sites");
  expect(await screen.findByText("Deactivated Yoast SEO on 2 sites")).toBeTruthy();
  expect(results()).toEqual([
    "BrokenDoneWordPress couldn't start on this site.",
    "NeverPlease check. Lost contact. The site shows no finished change so far.",
    "RefusedNothing changed. WordPress refused.",
    "LostDone",
  ]);
  expect(screen.getByRole("alert").textContent).toContain("doesn't start on 1 site");
  click(/^Attention/);
  expect(listed()).toEqual(["Broken"]);
});

test("stops before the next sites and finishes the ones that began", async () => {
  const finish: (() => void)[] = [];
  const names = Array.from({ length: 5 }, (_, n) => `Site ${n}`);
  const { changes } = switchable(names, () => new Promise((resolve) => finish.push(resolve)));
  await selectAll("plugin: yoast");
  click("Deactivate (5)");
  click("Deactivate on 5 sites");
  await waitFor(() => expect(finish).toHaveLength(3));
  // Another search must not hide what is going on.
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "nothing" } });
  expect((screen.getByRole("button", { name: "Add site" }) as HTMLButtonElement).disabled).toBe(true);
  click("Stop after the current sites");
  for (const end of finish) end();
  expect(await screen.findByText("Deactivated Yoast SEO on 3 sites")).toBeTruthy();
  expect(screen.getByText("2 sites not started.")).toBeTruthy();
  expect(changes()).toHaveLength(3);
});

test("backs up each site and updates it to the version that was shown", async () => {
  const versions = new Map([["Shop", "24.1"], ["Studio", "24.2"], ["Yard", "24.1"]]);
  const software = (name: string) => ({
    ...lists(name),
    plugins: [
      {
        ...yoast,
        active: true,
        version: versions.get(name),
        update: versions.get(name) === "24.1" ? "24.2" : null,
      },
    ],
    problem: null,
  });
  const updates: unknown[] = [];
  let isSaved = false;
  const calls = core({
    recovery_code: () => ({ code: "AAAA-BBBB", is_saved: isSaved }),
    recovery_code_saved: () => void (isSaved = true),
    site_list: () => [...versions.keys()].map((name) => ({ ...site, id: name, name })),
    software_list: () => [...versions.keys()].map(software),
    operation_confirm: () => "token",
    operation_run: (args) => {
      const { site, operation, input } = args as Record<string, string>;
      if (operation !== "plugins.update") return { result: software(site ?? "") };
      updates.push([site, input]);
      if (site === "Yard") failWith("WORDPRESS_ERROR", "The download failed.")();
      versions.set(site ?? "", "24.2");
      return { result: {} };
    },
  });
  await selectAll("plugin: yoast");
  click("Update (2)");
  expect(screen.getByText(/WPKeep backs up each site first/)).toBeTruthy();
  const planned = screen.getByRole("list", { name: "Sites that will change" });
  expect(planned.textContent).toBe("Shop24.1 to 24.2Yard24.1 to 24.2");
  click("Update on 2 sites");
  // Nobody could open a backup without the code.
  fireEvent.click(await screen.findByRole("button", { name: "I saved it, start the update" }));
  expect(await screen.findByText("Updated Yoast SEO on 1 site")).toBeTruthy();
  expect(calls.filter(([command]) => command === "backup_start").map(([, args]) => args)).toEqual([
    { site: "Shop", beforeUpdate: true },
    { site: "Yard", beforeUpdate: true },
  ]);
  const input = { name: yoast.file, from: "24.1", to: "24.2" };
  expect(updates).toEqual([["Shop", input], ["Yard", input]]);
  expect(results()).toEqual(["YardNothing changed. The download failed.", "ShopDone"]);
  expect(screen.queryByRole("button", { name: "Put back as before" })).toBeNull();
});

/** Three sites with an update. The overview says how each is backed up. */
function withUpdates(
  overview: SiteBackupView[],
  answers: Record<string, (args: unknown) => unknown> = {},
) {
  const updated: string[] = [];
  const calls = core({
    site_list: three,
    software_list: () =>
      three().map(({ id }) => ({
        ...lists(id),
        plugins: [{ ...yoast, version: "24.1", update: "25", active: true }],
      })),
    backup_overview: () => overview,
    operation_confirm: () => "token",
    operation_run: (args) => {
      const { site, operation } = args as Record<string, string>;
      if (operation === "plugins.update") updated.push(site ?? "");
      return {
        result: {
          ...lists(site ?? ""),
          plugins: [{ ...yoast, version: "25", update: null, active: true }],
          problem: null,
        },
      };
    },
    ...answers,
  });
  return { calls, updated };
}
const backedUp = (site: string, days: number | null, before_update = true): SiteBackupView => ({
  site,
  last_at: days === null ? null : new Date(Date.now() - days * 86_400_000).toISOString(),
  before_update,
});

test("updates WordPress itself, and doesn't hide a database that stayed old", async () => {
  const now = new Map([["Half", "7.0"], ["Shop", "7.0"]]);
  const software = (name: string) => ({
    ...lists(name),
    plugins: [],
    info: {
      wordpress_version: now.get(name),
      wordpress_update: now.get(name) === "7.0" ? "7.1" : null,
      php_version: "8.3",
      php_source: "command_line",
      wordpress_small_update: null,
      wordpress_updates_itself: null,
      multisite: false,
    },
    problem: null,
  });
  const updates: unknown[] = [];
  const calls = core({
    site_list: () => [...now.keys()].map((name) => ({ ...site, id: name, name })),
    software_list: () => [...now.keys()].map(software),
    operation_confirm: () => "token",
    operation_run: (args) => {
      const { site = "", operation, input } = args as Record<string, string>;
      if (operation === "system.info") return { result: software(site).info };
      if (operation !== "wordpress.update") return { result: software(site) };
      updates.push([site, input]);
      now.set(site, "7.1");
      if (site === "Half") failWith("PARTIAL_FAILURE", "Its database may be old.")();
      return { result: {} };
    },
  });
  await selectAll("example");
  click("Update WordPress (2)");
  expect(screen.getByText(/2 sites will get a big release/)).toBeTruthy();
  click("Update on 2 sites");
  expect(await screen.findByText("Updated WordPress on 1 site")).toBeTruthy();
  const input = { from: "7.0", to: "7.1" };
  expect(updates).toEqual([["Half", input], ["Shop", input]]);
  expect(results()).toEqual(["HalfPlease check. Its database may be old.", "ShopDone"]);
  expect(calls.filter(([command]) => command === "backup_start")).toHaveLength(2);
});

test("updates everything on several sites and says what stopped it", async () => {
  const items = [{ label: "Yoast SEO", state: "done", message: null }];
  const calls = core({
    site_list: three,
    software_list: () =>
      three().map(({ id }) => ({
        ...lists(id),
        plugins: [{ ...yoast, version: "24.1", update: "25", active: true }],
        problem: null,
      })),
    site_updates_start: () => null,
    site_updates_list: () => [],
    site_updates_wait: (args) => {
      const { site } = args as { site: string };
      if (site === "site-1") return { site, stage: "done", items, problem: null };
      if (site === "site-2") {
        return { site, stage: "failed", items, problem: "Its home page doesn't work." };
      }
      return {
        site,
        stage: "failed",
        items: [{ ...items[0], state: "not_started" }],
        problem: "The disk is full.",
      };
    },
  });
  await selectAll("example");
  click("Update everything (3)");
  expect(screen.getByText(/WPKeep backs up each site first/)).toBeTruthy();
  click("Update on 3 sites");
  expect(await screen.findByText("Updated everything on 1 site")).toBeTruthy();
  const all = results().join("|");
  expect(all).toContain("Please check. 1 of 1 updated. Its home page doesn't work.");
  expect(all).toContain("Nothing changed. The disk is full.");
  expect(calls.filter(([command]) => command === "site_updates_start")).toHaveLength(3);
  // The core makes the one backup itself.
  expect(calls.filter(([command]) => command === "backup_start")).toHaveLength(0);
});

test("leaves a site alone when its backup fails", async () => {
  const { calls, updated } = withUpdates(
    [backedUp("site-1", 1), backedUp("site-2", 1, false), backedUp("site-3", 1)],
    {
      backup_wait: (args) =>
        (args as { backup: string }).backup.endsWith("site-3")
          ? failWith("STORAGE_FAILED", "The disk is full.")()
          : null,
    },
  );
  await selectAll("plugin: yoast");
  click("Update (3)");
  expect(screen.getByText(/WPKeep backs up the other sites first/)).toBeTruthy();
  expect(screen.getByText(/Backups before updates are off for 1 site\./)).toBeTruthy();
  click("Update on 3 sites");
  expect(await screen.findByText("Updated Yoast SEO on 2 sites")).toBeTruthy();
  expect(updated.sort()).toEqual(["site-1", "site-2"]);
  expect(calls.filter(([command]) => command === "backup_start")).toHaveLength(2);
  expect(results()[0]).toBe(
    "StudioNothing changed. It couldn't be backed up. The disk is full.",
  );
});

test("stopping cancels the backups, and then updates nothing", async () => {
  const ends: (() => void)[] = [];
  const { calls, updated } = withUpdates([], {
    backup_wait: () =>
      new Promise((_, fail) => {
        ends.push(() => fail({ code: "CANCELLED", message: "", action: null }));
      }),
    backup_cancel: () => ends.shift()?.(),
  });
  await selectAll("plugin: yoast");
  click("Update (3)");
  click("Update on 3 sites");
  await waitFor(() => expect(ends).toHaveLength(3));
  click("Stop");
  expect(await screen.findByText("3 sites not started.")).toBeTruthy();
  expect(calls.filter(([command]) => command === "backup_cancel")).toHaveLength(3);
  expect(updated).toEqual([]);
});

test("finds the sites without a recent backup, and backs them up", async () => {
  const { calls, updated } = withUpdates([
    backedUp("site-1", 2),
    backedUp("site-2", 9),
    backedUp("site-3", null),
  ]);
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^Backup due 2/ }));
  expect(listed()).toEqual(["Shop", "Studio"]);
  fireEvent.click(screen.getByLabelText("Select all 2"));
  click("Back up (2)");
  expect(screen.getByRole("heading", { name: "Back up 2 sites?" })).toBeTruthy();
  click("Back up 2 sites");
  expect(await screen.findByText("Backed up 2 sites")).toBeTruthy();
  expect(calls.filter(([command]) => command === "backup_start").map(([, args]) => args)).toEqual([
    { site: "site-2", beforeUpdate: false },
    { site: "site-3", beforeUpdate: false },
  ]);
  expect(updated).toEqual([]);
});

test("shows and changes the details of the site that is selected", async () => {
  let sites = three();
  const calls = core({
    site_list: () => sites,
    site_update: (args) => {
      const { site, details } = args as { site: string; details: object };
      sites = sites.map((one) => (one.id === site ? { ...one, ...details } : one));
      return null;
    },
  });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^Shop/ }));
  const panel = () => within(screen.getByRole("complementary", { name: "Details" }));
  expect(panel().getByRole("heading", { name: "Shop" })).toBeTruthy();
  expect(panel().getByRole("button", { name: "Connect" })).toBeTruthy();
  fireEvent.change(panel().getByLabelText("Name"), { target: { value: "Bookshop" } });
  expect(panel().queryByRole("button", { name: "Connect" })).toBeNull();
  fireEvent.click(panel().getByRole("button", { name: "Undo" }));
  expect((panel().getByLabelText("Name") as HTMLInputElement).value).toBe("Shop");

  fireEvent.change(panel().getByLabelText("Name"), { target: { value: "Bookshop" } });
  fireEvent.click(panel().getByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(calls.some(([command]) => command === "site_update")).toBe(true));
  await emit("sites-changed");
  expect(await panel().findByRole("heading", { name: "Bookshop" })).toBeTruthy();

  fireEvent.click(panel().getByRole("button", { name: "Connect" }));
  expect(screen.getByRole("main", { name: "Bookshop" })).toBeTruthy();
});

test("moves through the sites and selects several with the keyboard", async () => {
  core({ site_list: three });
  render(<App />);
  const card = (name: RegExp) => screen.getByRole("button", { name });
  const key = (key: string, more = {}) =>
    fireEvent.keyDown(document.activeElement!, { key, ...more });
  (await screen.findByRole("button", { name: /^Bakery/ })).focus();
  key("End");
  expect(document.activeElement).toBe(card(/^Studio/));
  // Tab stops at one card only.
  expect(card(/^Studio/).tabIndex).toBe(0);
  expect(card(/^Bakery/).tabIndex).toBe(-1);
  key(" ", { ctrlKey: true });
  key("ArrowLeft");
  key(" ", { ctrlKey: true });
  expect(screen.getByText("2 selected")).toBeTruthy();
  // Without a search, one key must not select every site.
  key("a", { ctrlKey: true });
  expect(screen.getByText("2 selected")).toBeTruthy();
  fireEvent.click(card(/^Bakery/), { shiftKey: true });
  expect(screen.getByText("3 selected")).toBeTruthy();
  key("Enter");
  expect(screen.getByRole("main", { name: "Shop" })).toBeTruthy();
});

test("finds the sites with updates, and opens a group", async () => {
  const plugins = [{ ...yoast, active: true, update: "25" }];
  core({
    site_list: three,
    software_list: () => [{ ...lists("site-3"), plugins }, lists("site-2")],
  });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^Updates 1/ }));
  expect(listed()).toEqual(["Studio"]);
  fireEvent.click(screen.getByRole("button", { name: /^All sites/ }));
  fireEvent.click(screen.getByRole("button", { name: /^RunCloud/ }));
  expect(listed()).toHaveLength(3);
  fireEvent.click(screen.getByRole("button", { name: "Show these sites" }));
  expect(listed()).toEqual(["Bakery", "Shop"]);
});

test("adds a site on a server that is typed in the search", async () => {
  let sites: SiteView[] = [];
  core({
    site_list: () => sites,
    site_add: (args) => {
      const { details } = args as { details: object };
      sites = [{ ...site, ...details, id: "site-9", status: "registered", profiles: [] }];
      return "site-9";
    },
  });
  render(<App />);
  const box = await screen.findByRole("combobox");
  fireEvent.change(box, { target: { value: "bakery@ssh.example.com:2222" } });
  fireEvent.keyDown(box, { key: "Enter" });
  const form = within(screen.getByRole("complementary", { name: "Add a site" }));
  fireEvent.change(form.getByLabelText("Name"), { target: { value: "Bakery" } });
  fireEvent.change(form.getByLabelText("Address"), { target: { value: "https://bakery.test" } });
  fireEvent.click(form.getByRole("button", { name: "Add site" }));
  await waitFor(() => expect(sites).toHaveLength(1));
  await emit("sites-changed");
  expect(((await screen.findByLabelText("Server")) as HTMLInputElement).value).toBe("ssh.example.com");
  expect((screen.getByLabelText("Port") as HTMLInputElement).value).toBe("2222");
  expect((screen.getByLabelText("User name") as HTMLInputElement).value).toBe("bakery");
});

const uptime = (site: string, state: UptimeView["state"], problem: string | null): UptimeView => ({
  site,
  state,
  problem,
  since: "2026-12-29T04:00:00Z",
  checked_at: "2026-12-30T04:00:00Z",
});

test("points out a website that is down, and not one that nobody is sure about", async () => {
  let list = [uptime("site-1", "up", null), uptime("site-2", "unclear", "It refused the check.")];
  core({
    site_list: () => [site, { ...site, id: "site-2", name: "Cycles" }],
    uptime_list: () => list,
  });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^Cycles/ }));
  await screen.findByText(/can't tell if the website is up\. It refused the check\./);
  expect(screen.getByRole("button", { name: "Attention 0" })).toBeTruthy();

  list = [uptime("site-1", "down", "Visitors see an error."), uptime("site-2", "up", null)];
  await emit("uptime-changed");
  fireEvent.click(await screen.findByRole("button", { name: "Attention 1" }));
  const card = screen.getByRole("listitem", { name: "Bakery" });
  expect(within(card).getByText("Website is down").title).toBe("Visitors see an error.");
  expect(screen.queryByRole("listitem", { name: "Cycles" })).toBeNull();
});

test("checks one website when asked", async () => {
  let list: UptimeView[] = [];
  let finish = () => {};
  const calls = core({
    uptime_list: () => list,
    uptime_check: () => new Promise<void>((resolve) => (finish = resolve)),
  });
  await openBakery();
  const website = within(screen.getByRole("region", { name: "Website" }));
  expect(website.getByText(/hasn't checked yet/)).toBeTruthy();
  fireEvent.click(website.getByRole("button", { name: "Check website" }));
  expect((await website.findByRole<HTMLButtonElement>("button", { name: "Checking…" })).disabled).toBe(true);
  expect(calls).toContainEqual(["uptime_check", { site: "site-1" }]);

  list = [uptime("site-1", "down", "Its server can't be reached.")];
  await emit("uptime-changed");
  finish();
  expect((await website.findByRole("alert")).textContent).toContain("Its server can't be reached.");
  await website.findByRole("button", { name: "Check website" });
});

test("doesn't offer to check a paused website", async () => {
  core({ site_list: () => [{ ...site, paused: true, status: "paused" }] });
  await openBakery();
  expect(screen.queryByRole("region", { name: "Website" })).toBeNull();
});
