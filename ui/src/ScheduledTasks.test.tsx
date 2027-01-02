// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { CronStatusOutput } from "./generated/CronStatusOutput";
import { ScheduledTasks } from "./ScheduledTasks";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
});

const hourAgo = new Date(Date.now() - 3_600_000).toISOString();
const late: CronStatusOutput = {
  disabled: true,
  address: null,
  scheduled: 9,
  overdue: 2,
  overdue_tasks: [
    { hook: "publish_future_post", due_at: hourAgo },
    { hook: "<b>mail</b>", due_at: hourAgo },
  ],
  next_at: null,
};
const clear: CronStatusOutput = { ...late, overdue: 0, overdue_tasks: [], next_at: hourAgo };

const failWith = (message: string) => () => {
  throw { code: "POLICY_BLOCKED", message, action: null };
};

function core(answers: Record<string, () => unknown>) {
  const calls: string[] = [];
  mockIPC((command) => {
    calls.push(command);
    const standard: typeof answers = {
      cron_last: () => null,
      operation_run: () => ({ result: late }),
      operation_confirm: () => "token",
      cron_run: () => ({ state: "asked", problem: null, asked_at: hourAgo }),
      cron_server_line: () => "*/5 * * * * curl 'x'",
    };
    return (answers[command] ?? standard[command])?.();
  });
  return calls;
}

const show = (props: Partial<Parameters<typeof ScheduledTasks>[0]> = {}) =>
  render(
    <ScheduledTasks
      site="site-1"
      name="Bakery"
      isLive
      isPaused={false}
      canRead
      reads={1}
      hidden={false}
      {...props}
    />,
  );

test("says what is overdue and why", async () => {
  core({});
  show();
  expect(await screen.findByText(/^2 tasks overdue. The oldest has waited 1 hour/)).toBeTruthy();
  expect(screen.getByText("publish_future_post, <b>mail</b>")).toBeTruthy();
  expect(screen.getByText(/DISABLE_WP_CRON is on/)).toBeTruthy();
});

test("runs the tasks of a live site only after a yes, and then looks again", async () => {
  let status = late;
  const calls = core({
    operation_run: () => ({ result: status }),
    cron_run: () => {
      status = clear;
      return { state: "asked", problem: null, asked_at: hourAgo };
    },
  });
  show();
  await screen.findByText(/^2 tasks overdue/);
  fireEvent.click(screen.getByRole("button", { name: "Run now" }));
  expect(calls).not.toContain("cron_run");
  fireEvent.click(screen.getByRole("button", { name: "Run tasks" }));
  expect(await screen.findByText(/^Nothing is overdue/, {}, { timeout: 5000 })).toBeTruthy();
  expect(screen.getByText(/^WPKeep last asked this site/)).toBeTruthy();
});

test("a site without SSH can still be asked, and its refusal shows", async () => {
  const calls = core({
    cron_run: () => ({ state: "failed", problem: "Refused.", asked_at: hourAgo }),
  });
  show({ canRead: false, isLive: false });
  fireEvent.click(screen.getByRole("button", { name: "Run now" }));
  expect((await screen.findByRole("alert")).textContent).toMatch(/^Refused. WPKeep tried at/);
  expect(calls).not.toContain("operation_run");
});

test("shows why WPKeep didn't ask", async () => {
  core({ cron_run: failWith("WPKeep is changing this site.") });
  show({ canRead: false, isLive: false });
  fireEvent.click(screen.getByRole("button", { name: "Run now" }));
  expect((await screen.findByRole("alert")).textContent).toBe("WPKeep is changing this site.");
});

test("gives the line for the server's own cron", async () => {
  core({});
  const writeText = vi.fn(() => Promise.resolve());
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  show();
  fireEvent.click(screen.getByRole("button", { name: "Run tasks without WPKeep" }));
  fireEvent.click(await screen.findByRole("button", { name: "Copy" }));
  expect(await screen.findByRole("button", { name: "Copied" })).toBeTruthy();
  expect(writeText).toHaveBeenCalledWith("*/5 * * * * curl 'x'");
  vi.unstubAllGlobals();
});
