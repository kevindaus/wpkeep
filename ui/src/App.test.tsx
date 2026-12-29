// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import { App } from "./App";
import type { SiteView } from "./generated/SiteView";

afterEach(async () => {
  cleanup();
  // The app stops listening a moment after it closes, and needs the fake core.
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
});

const site: SiteView = {
  id: "site-1",
  name: "Bakery",
  url: "https://bakery.example.com",
  environment: "production",
  linked_site: null,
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

const failWith = (code: string, message: string) => () => {
  throw { code, message, action: null };
};

test("lists each site with its status", async () => {
  core();
  render(<App />);
  const card = await screen.findByRole("listitem", { name: "Bakery" });
  expect(within(card).getByText("Connected")).toBeTruthy();
  expect(within(card).getByText("Working")).toBeTruthy();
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
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Shop" } });
  fireEvent.change(screen.getByLabelText("Address"), { target: { value: "https://shop.test" } });
  fireEvent.change(screen.getByLabelText("Environment"), { target: { value: "staging" } });
  fireEvent.click(screen.getByRole("button", { name: "Add site" }));
  expect(await screen.findByText("Enter a full address.")).toBeTruthy();

  refuse = false;
  fireEvent.click(screen.getByRole("button", { name: "Add site" }));
  await waitFor(() => expect(screen.queryByLabelText("Name")).toBeNull());
  expect(calls.filter(([command]) => command === "site_add").pop()?.[1]).toEqual({
    details: {
      name: "Shop",
      url: "https://shop.test",
      environment: "staging",
      linked_site: null,
    },
  });
});

test("sends a password once and then forgets it", async () => {
  const calls = core();
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Change password" }));
  const field = screen.getByLabelText("Password for SSH") as HTMLInputElement;
  expect(field.type).toBe("password");
  fireEvent.change(field, { target: { value: "demo" } });
  fireEvent.click(screen.getByRole("button", { name: "Save password" }));
  await waitFor(() => expect(screen.queryByLabelText("Password for SSH")).toBeNull());
  expect(calls).toContainEqual([
    "credential_set",
    { profile: "profile-1", kind: "password", secret: "demo" },
  ]);
  fireEvent.click(screen.getByRole("button", { name: "Change password" }));
  expect((screen.getByLabelText("Password for SSH") as HTMLInputElement).value).toBe("");
});

test("shows why a test failed", async () => {
  core({ profile_test: failWith("AUTH_REJECTED", "The server rejected the saved password.") });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Test SSH" }));
  expect((await screen.findByRole("alert")).textContent).toContain("rejected");
});

test("removes a site only after a second click", async () => {
  const calls = core();
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Remove site" }));
  expect(calls.some(([command]) => command === "site_remove")).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Remove Bakery" }));
  await waitFor(() => expect(calls).toContainEqual(["site_remove", { site: "site-1" }]));
});

test("cancels the operation that is running", async () => {
  const calls = core({ operation_run: () => new Promise(() => {}) });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Show versions" }));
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
