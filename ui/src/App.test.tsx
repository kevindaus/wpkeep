// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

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
    app_info: () => ({ name: "WPKeep", version: "1.2.3", connection_kinds: ["ssh", "agent"] }),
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
