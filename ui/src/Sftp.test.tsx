// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { App } from "./App";
import { whyNotNow } from "./changes";
import type { ProfileView } from "./generated/ProfileView";
import type { SiteView } from "./generated/SiteView";

afterEach(async () => {
  cleanup();
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
  localStorage.clear();
});

const server = { host: "sftp.example.com", port: "2222", user: "bakery" };
const sftp: ProfileView = {
  id: "sftp-1",
  kind: "sftp",
  enabled: true,
  has_credential: true,
  settings: { ...server, path: "/public_html" },
  state: "ok",
  last_error: null,
  problem: null,
  last_checked_at: null,
};
const ssh: ProfileView = { ...sftp, id: "ssh-1", kind: "ssh" };
const siteWith = (...profiles: ProfileView[]): SiteView => ({
  id: "site-1",
  name: "Bakery",
  url: "https://bakery.example.com",
  environment: "production",
  linked_site: null,
  category: null,
  tags: [],
  found_address: null,
  paused: false,
  status: profiles.every((profile) => profile.state === "ok") ? "ready" : "action_needed",
  profiles,
});

type Answers = Record<string, () => unknown>;

/** Opens the site. `show` replaces its connections, as the core would. */
async function open(profiles: ProfileView[], answers: Answers = {}) {
  let site = siteWith(...profiles);
  const calls: [string, unknown][] = [];
  const standard: Answers = {
    app_info: () => ({
      name: "WPKeep",
      version: "1.2.3",
      connection_kinds: ["ssh", "sftp", "agent"],
      updates: false,
    }),
    vault_status: () => "ready",
    site_list: () => [site],
    connection_log: () => [],
    software_list: () => [],
    health_list: () => [],
    uptime_list: () => [],
    backup_list: () => [],
    backup_overview: () => [],
    auto_updates_overview: () => [],
    auto_updates_history: () => [],
  };
  mockIPC(
    (command, args) => {
      calls.push([command, args]);
      return { ...standard, ...answers }[command]?.() ?? null;
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.doubleClick(await screen.findByRole("button", { name: /^Bakery/ }));
  const show = (...next: ProfileView[]) =>
    act(async () => {
      site = siteWith(...next);
      await emit("sites-changed");
    });
  const sent = (command: string) =>
    calls.filter(([name]) => name === command).map(([, args]) => args);
  return { show, sent };
}

const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

test("adds SFTP without knowing the folder, and chooses it later", async () => {
  const { show, sent } = await open([], {
    profile_find_sites: () => [
      { folder: "/public_html", wordpress_version: "7.0" },
      { folder: "/public_html/blog", wordpress_version: null },
    ],
  });
  press("Add SFTP");
  type("Server", server.host);
  type("Port", server.port);
  type("User name", server.user);
  expect(screen.queryByLabelText(/WP-CLI/)).toBeNull();
  press("Continue");
  await waitFor(() =>
    expect(sent("profile_add")).toEqual([
      { site: "site-1", kind: "sftp", settings: { ...server, path: "" } },
    ]),
  );

  const added = { ...sftp, settings: { ...server, path: "" }, state: "unverified" as const };
  await show({ ...added, has_credential: false });
  // A key can't be set up without commands.
  const ways = screen.getAllByRole("radio").map((way) => way.parentElement?.textContent);
  expect(ways).toEqual(["Password, saved in WPKeep", "Private key file"]);
  type("Password for SFTP", "wpkeep-fake-secret");
  press("Save password");
  await waitFor(() => expect(sent("credential_set")).toHaveLength(1));

  await show({ ...added, state: "action_needed", last_error: "INVALID_INPUT" });
  press("Look for WordPress");
  const choice = within(await screen.findByRole("region", { name: "Site folder" }));
  expect(await choice.findByText(/WordPress in 2 folders/)).toBeTruthy();
  press("Use /public_html");
  await waitFor(() =>
    expect(sent("profile_update")).toEqual([
      { profile: "sftp-1", settings: { ...server, path: "/public_html" }, enabled: true },
    ]),
  );
});

test("SSH looks for the folder at once, and the user only chooses", async () => {
  const settings = { ...server, path: "", wp_cli: "" };
  const { show, sent } = await open([], {
    profile_find_sites: () => [
      { folder: "/home/bakery/webapps/shop", wordpress_version: "7.0" },
      { folder: "/home/bakery/webapps/blog", wordpress_version: "7.0" },
    ],
  });
  press("Add SSH");
  type("Server", server.host);
  type("Port", server.port);
  type("User name", server.user);
  press("Continue");
  await waitFor(() =>
    expect(sent("profile_add")).toEqual([{ site: "site-1", kind: "ssh", settings }]),
  );

  await show({ ...ssh, settings, state: "action_needed", last_error: "INVALID_INPUT" });
  fireEvent.click(await screen.findByRole("button", { name: "Use /home/bakery/webapps/blog" }));
  await waitFor(() =>
    expect(sent("profile_update")).toEqual([
      {
        profile: "ssh-1",
        settings: { ...settings, path: "/home/bakery/webapps/blog" },
        enabled: true,
      },
    ]),
  );
  expect(sent("profile_find_sites")).toEqual([{ profile: "ssh-1" }]);
});

test("a site with SSH can use the same login for its files", async () => {
  const { sent } = await open([ssh]);
  press("Add SFTP");
  press("Use the SSH login");
  await waitFor(() => expect(sent("sftp_like_ssh")).toEqual([{ site: "site-1" }]));
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "Use the SSH login" })).toBeNull(),
  );
});

test("a site with SFTP alone isn't asked for what it can't tell", async () => {
  const { sent } = await open([sftp]);
  expect(screen.getByText(/SFTP shows files only/)).toBeTruthy();
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Read again" }).disabled).toBe(true);
  expect(sent("operation_run")).toEqual([]);
  expect(whyNotNow(siteWith(sftp))).toBe("Needs SSH or the agent");
});

test("files with another database are not taken for the same site", async () => {
  await open([{ ...sftp, state: "action_needed", last_error: "IDENTITY_MISMATCH" }], {
    identity_offered: () => ({
      finding: "finding-1",
      known_address: "https://bakery.example.com",
      found_address: "",
    }),
  });
  expect(await screen.findByText(/use another database/)).toBeTruthy();
});
