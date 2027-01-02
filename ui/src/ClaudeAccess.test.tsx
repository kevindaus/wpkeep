// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { ClaudeAccess } from "./ClaudeAccess";
import type { ClaudeView } from "./generated/ClaudeView";

afterEach(async () => {
  cleanup();
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
});

const sites = [
  { id: "a", name: "Bakery" },
  { id: "b", name: "Florist" },
];

/** Keeps what is saved, like the core. */
function show(start: Partial<ClaudeView> = {}, connect: () => unknown = () => null) {
  const state: ClaudeView = { is_on: false, sites: [], can_connect: true, asked: [], requests: [], ...start };
  const calls: string[] = [];
  mockIPC(
    (command, args) => {
      calls.push(command);
      if (command === "claude_status") return structuredClone(state);
      if (command === "claude_connect") return connect();
      if (command === "claude_save") {
        const saved = args as unknown as { isOn: boolean; sites: string[] };
        Object.assign(state, { is_on: saved.isOn, sites: saved.sites });
      }
      return null;
    },
    { shouldMockEvents: true },
  );
  render(<ClaudeAccess sites={sites} onClose={() => {}} />);
  return { state, calls };
}

const button = (name: string) => screen.findByRole<HTMLButtonElement>("button", { name });

test("nothing is shared until the user picks a site and connects", async () => {
  const { state, calls } = show();
  expect((await button("Connect to Claude")).disabled).toBe(true);
  fireEvent.click(screen.getByLabelText("Bakery"));
  await waitFor(() => expect(state.sites).toEqual(["a"]));
  expect(state.is_on).toBe(false);

  await waitFor(async () => expect((await button("Connect to Claude")).disabled).toBe(false));
  fireEvent.click(await button("Connect to Claude"));
  await screen.findByText("On. Claude can see 1 site.");
  expect(state).toMatchObject({ is_on: true, sites: ["a"] });
  expect(calls.indexOf("claude_connect")).toBeLessThan(calls.lastIndexOf("claude_save"));
  screen.getByText(/Choose Install there/);
});

test("it stays off when the Claude app can't be opened", async () => {
  const { state } = show({ sites: ["a"] }, () => {
    throw { code: "UNSUPPORTED", message: "No Claude app." };
  });
  fireEvent.click(await button("Connect to Claude"));
  expect((await screen.findByRole("alert")).textContent).toBe("No Claude app.");
  expect(state.is_on).toBe(false);
});

test("switching off keeps the choice of sites", async () => {
  const { state } = show({ is_on: true, sites: ["a", "b"] });
  fireEvent.click(await button("Switch off"));
  await button("Connect to Claude");
  expect(state).toMatchObject({ is_on: false, sites: ["a", "b"] });
});

test("the history says what Claude asked for, and grows by itself", async () => {
  const { state } = show({ is_on: true, sites: ["a"] });
  await screen.findByText("Nothing yet.");
  const at = "2027-01-02T04:00:00Z";
  state.asked = [
    { at, tool: "read_site_again", site_names: ["Bakery"], was_answered: true, change: null, outcome: null },
    { at, tool: "ask_to_back_up", site_names: ["Bakery"], was_answered: true, change: "Make a backup", outcome: "denied" },
    { at, tool: "get_site", site_names: [], was_answered: false, change: null, outcome: null },
  ];
  await emit("claude-asked");
  await screen.findByText(/Logged in and read Bakery/);
  screen.getByText(/Asked about Bakery: Make a backup. You didn't allow it/);
  screen.getByText(/Looked at a site that isn't shared \(not answered\)/);
});

test("it says when this computer can't connect", async () => {
  show({ can_connect: false });
  await screen.findByText("The Claude app takes extensions on macOS and Windows only.");
  expect(screen.queryByRole("button", { name: "Connect to Claude" })).toBeNull();
});
