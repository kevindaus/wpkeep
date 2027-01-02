// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { ClaudeRequests } from "./ClaudeRequests";
import type { ClaudeRequestView } from "./generated/ClaudeRequestView";

afterEach(async () => {
  cleanup();
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
});

const request: ClaudeRequestView = {
  id: "one",
  site_name: "Bakery",
  is_live: true,
  title: "Install an update",
  details: ["Elementor (elementor/elementor.php): 3.1 to 4.0"],
  state: "waiting",
  problem: null,
  expires_at: new Date(Date.now() + 300_000).toISOString(),
};

function show() {
  const requests: ClaudeRequestView[] = [];
  const decisions: unknown[] = [];
  mockIPC(
    (command, args) => {
      if (command === "claude_status") {
        return structuredClone({ is_on: true, sites: [], can_connect: true, asked: [], requests });
      }
      if (command === "claude_decide") {
        decisions.push(args);
        const { isAllowed } = args as { isAllowed: boolean };
        requests[0] = { ...request, state: isAllowed ? "working" : "denied" };
      }
      return null;
    },
    { shouldMockEvents: true },
  );
  render(<ClaudeRequests />);
  return { requests, decisions };
}

async function ask(requests: ClaudeRequestView[], change: Partial<ClaudeRequestView> = {}) {
  requests[0] = { ...request, ...change };
  await new Promise((resolve) => setTimeout(resolve));
  await emit("claude-asked");
}

const button = (name: string) => screen.findByRole<HTMLButtonElement>("button", { name });

test("a change starts only with a click, and not in the first second", async () => {
  const { requests, decisions } = show();
  await ask(requests);
  await screen.findByText("Claude asks: Install an update on Bakery?");
  screen.getByText("Elementor (elementor/elementor.php): 3.1 to 4.0");
  screen.getByText(/Visitors use this site/);
  const allow = await button("Allow");
  fireEvent.click(allow);
  expect(decisions).toEqual([]);
  await waitFor(() => expect(allow.disabled).toBe(false), { timeout: 2000 });
  fireEvent.click(allow);
  await screen.findByText(/working on it/);
  expect(decisions).toEqual([{ request: "one", isAllowed: true }]);

  await ask(requests, { state: "failed", problem: "Nothing changed." });
  await screen.findByText("Nothing changed.");
  fireEvent.click(await button("Close"));
  expect(screen.queryByText("Nothing changed.")).toBeNull();
});

test("a refusal works at once and removes the question", async () => {
  const { requests, decisions } = show();
  await ask(requests);
  fireEvent.click(await button("Don't allow"));
  await waitFor(() => expect(screen.queryByText(/Claude asks/)).toBeNull());
  expect(decisions).toEqual([{ request: "one", isAllowed: false }]);
});
