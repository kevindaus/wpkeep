// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { App } from "./App";

afterEach(() => {
  cleanup();
  clearMocks();
});

test("shows the version the core reports", async () => {
  mockIPC((command) => {
    if (command === "app_info") return { name: "WPKeep", version: "1.2.3" };
  });
  render(<App />);
  expect(await screen.findByText("Version 1.2.3")).toBeTruthy();
});

test("says so when the core cannot be reached", async () => {
  mockIPC(() => {
    throw new Error("refused");
  });
  render(<App />);
  expect((await screen.findByRole("alert")).textContent).toContain("couldn't start");
});
