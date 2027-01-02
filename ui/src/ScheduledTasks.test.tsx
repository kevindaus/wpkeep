// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { CronStatusOutput } from "./generated/CronStatusOutput";
import { ScheduledTasks } from "./ScheduledTasks";

afterEach(async () => {
  cleanup();
  // It stops listening a moment later.
  await new Promise((resolve) => setTimeout(resolve));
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

const saved: unknown[] = [];

function core(answers: Record<string, () => unknown>) {
  const calls: string[] = [];
  const answer = (command: string, input: unknown) => {
    calls.push(command);
    if (command === "cron_settings_save") saved.push(input);
    const standard: typeof answers = {
      cron_last: () => null,
      cron_settings: () => ({ shared: { every: 15 }, own: null }),
      operation_run: () => ({ result: late }),
      operation_confirm: () => "token",
      cron_run: () => ({ state: "asked", problem: null, asked_at: hourAgo }),
      cron_server_line: () => "*/5 * * * * curl 'x'",
    };
    return (answers[command] ?? standard[command])?.();
  };
  mockIPC(answer, { shouldMockEvents: true });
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

test("says how often tasks run by themselves, and a site can have its own setting", async () => {
  let view: { shared: unknown; own: unknown } = { shared: { every: 15 }, own: null };
  core({
    cron_settings: () => view,
    cron_settings_save: () => {
      view = { ...view, own: { every: 60 } };
    },
  });
  show();
  await screen.findByText("WPKeep runs overdue tasks every 15 minutes while it is open.");
  fireEvent.click(screen.getByRole("button", { name: "Change automatic runs" }));
  const often = await screen.findByLabelText<HTMLSelectElement>("Run overdue tasks");
  expect(often.selectedOptions[0]?.textContent).toMatch(/^The same as all live sites/);
  fireEvent.change(often, { target: { value: "60" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await screen.findByText("WPKeep runs overdue tasks every hour while it is open.");
  expect(saved).toEqual([{ site: "site-1", settings: { every: 60 } }]);
});

test("the setting for live sites isn't used for a test copy", async () => {
  core({});
  show({ isLive: false });
  expect(await screen.findByText("WPKeep doesn't run this site's tasks by itself.")).toBeTruthy();
});

test("shows a run that WPKeep started by itself", async () => {
  let last: unknown = null;
  core({ cron_last: () => last });
  show({ canRead: false });
  await screen.findByText(/^WPKeep runs overdue tasks/);
  last = { state: "asked", problem: null, asked_at: hourAgo };
  await emit("cron-changed");
  expect(await screen.findByText(/^WPKeep last asked this site/)).toBeTruthy();
});

test("says when the tasks ran over SSH instead", async () => {
  core({ cron_last: () => ({ state: "ran", problem: null, asked_at: hourAgo }) });
  show();
  expect(await screen.findByText(/^WPKeep last ran the tasks over SSH/)).toBeTruthy();
});
