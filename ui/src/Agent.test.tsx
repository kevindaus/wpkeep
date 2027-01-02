// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { App } from "./App";
import { plan } from "./changes";
import type { AgentSiteView } from "./generated/AgentSiteView";
import type { ProfileView } from "./generated/ProfileView";
import type { SiteView } from "./generated/SiteView";

afterEach(async () => {
  cleanup();
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
  localStorage.clear();
});

const ssh: ProfileView = {
  id: "ssh-1",
  kind: "ssh",
  enabled: true,
  has_credential: true,
  settings: {},
  state: "ok",
  last_error: null,
  problem: null,
  last_checked_at: null,
};
const unpaired: ProfileView = {
  ...ssh,
  id: "agent-1",
  kind: "agent",
  settings: { url: "https://bakery.example.com/wpkeep-agent-1/agent.php", agent: "1" },
  state: "action_needed",
  last_error: "NOT_GRANTED",
};
const paired: ProfileView = {
  ...unpaired,
  settings: { ...unpaired.settings, key: "AAAA" },
  state: "ok",
  last_error: null,
};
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
  status: profiles.some((profile) => profile.state === "ok") ? "ready" : "action_needed",
  profiles,
});
const found: AgentSiteView = {
  address: "https://bakery.example.com",
  name: "The Bakery",
  wordpress_version: "7.0",
  php_version: "8.3.6",
  instead_of: null,
};

type Answers = Record<string, (args: Record<string, unknown>) => unknown>;

/** Opens the site. `show` replaces its connections, as the core would. */
async function open(profiles: ProfileView[], answers: Answers = {}) {
  let site = siteWith(...profiles);
  const calls: [string, unknown][] = [];
  const standard: Answers = {
    app_info: () => ({
      name: "WPKeep",
      version: "1.2.3",
      connection_kinds: ["ssh", "agent"],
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
    agent_about: () => ({
      address: "https://bakery.example.com/wpkeep-agent-1/agent.php",
      folder: "wpkeep-agent-1",
      version: "1.0.0",
      update: null,
    }),
  };
  mockIPC(
    (command, args) => {
      calls.push([command, args]);
      return { ...standard, ...answers }[command]?.(args as Record<string, unknown>) ?? null;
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
const failWith = (code: string, message: string) => () => {
  throw { code, message, action: null };
};

test("adds an agent by hand and pairs it after the user agrees", async () => {
  let chosen = false;
  const { show, sent } = await open([], {
    agent_save_zip: () => chosen,
    agent_check: () => found,
  });
  press("Add WPKeep agent");
  // Without SSH or SFTP, only the file is on offer.
  expect(screen.queryByRole("button", { name: "Let WPKeep put it there" })).toBeNull();
  fireEvent.change(screen.getByLabelText("Address of the folder with WordPress"), {
    target: { value: "https://bakery.example.com/wp" },
  });
  press("Save a ZIP file to upload");
  await waitFor(() => expect(sent("agent_save_zip")).toHaveLength(1));
  // No file was chosen, so the form stays.
  await waitFor(() =>
    expect(
      screen.getByRole<HTMLButtonElement>("button", { name: "Save a ZIP file to upload" }).disabled,
    ).toBe(false),
  );
  chosen = true;
  press("Save a ZIP file to upload");
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "Save a ZIP file to upload" })).toBeNull(),
  );
  expect(sent("agent_save_zip").at(-1)).toEqual({
    site: "site-1",
    address: "https://bakery.example.com/wp",
  });

  await show(unpaired);
  expect(screen.getByText("Not paired yet")).toBeTruthy();
  press("Check");
  const question = within(await screen.findByRole("region", { name: "Pair the agent" }));
  expect(await question.findByText("The Bakery")).toBeTruthy();
  expect(sent("agent_confirm")).toEqual([]);
  press("Yes, pair it");
  await waitFor(() => expect(sent("agent_confirm")).toEqual([{ profile: "agent-1" }]));
  await show(paired);
  expect(screen.getByText("Working")).toBeTruthy();
});

const sftp = {
  ...ssh,
  id: "sftp-1",
  kind: "sftp",
  settings: { user: "bakery", path: "/public_html" },
};

test.each([
  ["SSH", ssh],
  ["SFTP", sftp],
])("puts the agent on the site over %s", async (_, profile) => {
  const { sent } = await open([profile]);
  press("Add WPKeep agent");
  press("Let WPKeep put it there");
  await waitFor(() =>
    expect(sent("agent_install")).toEqual([
      { site: "site-1", address: "https://bakery.example.com" },
    ]),
  );
  expect(sent("agent_save_zip")).toEqual([]);
});

test("as root, SFTP doesn't put anything on a site", async () => {
  await open([{ ...sftp, settings: { ...sftp.settings, user: "root" } }]);
  press("Add WPKeep agent");
  expect(screen.queryByRole("button", { name: "Let WPKeep put it there" })).toBeNull();
});

test("a site with only SFTP goes to a paired agent and back", async () => {
  const { show, sent } = await open([sftp], {
    agent_check: () => found,
    agent_remove: () => ({
      folder: "wpkeep-agent-1",
      is_gone: true,
      may_be_left: "wpkeep-agent-1-private",
    }),
  });
  press("Add the agent");
  press("Let WPKeep put it there");
  await waitFor(() => expect(sent("agent_install")).toHaveLength(1));
  await show(sftp, unpaired);
  expect(screen.queryByRole("button", { name: "Add the agent" })).toBeNull();
  press("Check");
  fireEvent.click(await screen.findByRole("button", { name: "Yes, pair it" }));
  await waitFor(() => expect(sent("agent_confirm")).toHaveLength(1));
  await show(sftp, paired);
  press("Remove WPKeep agent");
  press("Remove the agent");
  expect(await screen.findByText("The agent is gone from the site.")).toBeTruthy();
  expect(screen.getByText(/wpkeep-agent-1-private may still be/)).toBeTruthy();
});

test.each([
  [{ ...found, address: "https://other.example.com" }, /You entered https:\/\/bakery/],
  [
    { ...found, address: "https://other.example.com", instead_of: "https://bakery.example.com" },
    /WPKeep knows this site as https:\/\/bakery/,
  ],
  [{ ...found, instead_of: "https://bakery.example.com" }, /another database/],
])("warns about an agent on another site", async (answer, warning) => {
  await open([unpaired], { agent_check: () => answer });
  press("Check");
  expect(await screen.findByText(warning)).toBeTruthy();
});

test("says what is wrong with a new agent and can make another", async () => {
  await open([unpaired], {
    agent_check: failWith("REQUEST_REJECTED", "This agent is more than a day old."),
  });
  press("Check");
  expect(await screen.findByText("This agent is more than a day old.")).toBeTruthy();
  press("Make a new agent");
  expect(screen.getByLabelText("Address of the folder with WordPress")).toBeTruthy();
});

test("shows an agent's version and updates it", async () => {
  let version = "1.0.0";
  const { sent } = await open([paired], {
    agent_about: () => ({
      address: "",
      folder: "wpkeep-agent-1",
      version,
      update: version === "1.0.0" ? "1.1.0" : null,
    }),
    agent_update: () => {
      version = "1.1.0";
    },
  });
  press("Show details");
  expect(await screen.findByText("Version 1.1.0 of the agent is available.")).toBeTruthy();
  press("Update the agent");
  await waitFor(() => expect(screen.queryByRole("button", { name: "Update the agent" })).toBeNull());
  expect(screen.getByText("1.1.0")).toBeTruthy();
  expect(sent("agent_update")).toEqual([{ profile: "agent-1" }]);
});

test("removes an agent, and forgets one out of reach only if the user insists", async () => {
  const { show, sent } = await open([paired], {
    agent_remove: ({ anyway }) => {
      if (!anyway) failWith("CONNECT_TIMEOUT", "The site didn't answer in time.")();
      return { folder: "wpkeep-agent-1", is_gone: false, may_be_left: null };
    },
  });
  press("Remove WPKeep agent");
  expect(screen.queryByRole("button", { name: "Remove it only from WPKeep" })).toBeNull();
  press("Remove the agent");
  expect(await screen.findByText("The site didn't answer in time.")).toBeTruthy();
  press("Remove it only from WPKeep");
  expect(await screen.findByText(/Delete the folder wpkeep-agent-1/)).toBeTruthy();
  await show();
  // It outlives the connection it is about.
  expect(screen.getByText(/Delete the folder wpkeep-agent-1/)).toBeTruthy();
  expect(sent("agent_remove")).toEqual([
    { profile: "agent-1", anyway: false },
    { profile: "agent-1", anyway: true },
  ]);
});

test("a site with only the agent can be read, but not changed or backed up", async () => {
  const { sent } = await open([paired]);
  await waitFor(() => expect(sent("operation_run")).toHaveLength(4));
  const button = screen.getByRole<HTMLButtonElement>("button", { name: "Back up now" });
  expect(button.disabled).toBe(true);
  expect(screen.getByText(/need an SSH connection to this site/)).toBeTruthy();
  // The agent has no login that a user could type.
  expect(screen.queryByRole("button", { name: "Change login" })).toBeNull();

  const site = { ...siteWith(paired), software: undefined, backup: undefined };
  const skipped = { skip: "Needs an SSH connection" };
  expect(plan(site, { verb: "backup", target: "site" })).toEqual(skipped);
  expect(plan(site, { verb: "deactivate", target: "all" })).toEqual(skipped);
});
