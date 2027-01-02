// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import { App } from "./App";
import type { Finding } from "./generated/Finding";
import type { HealthView } from "./generated/HealthView";
import type { SiteView } from "./generated/SiteView";
import { Health } from "./Health";

afterEach(async () => {
  cleanup();
  // The app stops listening a moment after it closes, and needs the fake core.
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
  localStorage.clear();
});

const healthy: HealthView = {
  site: "site-1",
  findings: [],
  unknown: [],
  has_settings: true,
  has_outside: true,
  problem: null,
  checked_at: "2027-01-02T03:00:00Z",
};
const problem = (finding: Finding, ignored = false) => ({
  finding,
  level: "problem" as const,
  ignored,
});
const late: Finding = { check: "late_tasks", count: 2, since: "2027-01-01T03:00:00Z" };

function core(answers: Record<string, (args: unknown) => unknown> = {}) {
  const calls: [string, unknown][] = [];
  mockIPC(
    (command, args) => {
      calls.push([command, args]);
      return answers[command]?.(args);
    },
    { shouldMockEvents: true },
  );
  return calls;
}

const show = (health: HealthView | undefined, props = {}) =>
  render(
    <Health
      site="site-1"
      health={health}
      isPaused={false}
      reader="ssh"
      busy={false}
      onShowTasks={() => {}}
      {...props}
    />,
  );

test("says when nothing is wrong, and when nobody has looked", () => {
  core();
  show(undefined);
  expect(screen.getByRole("status").textContent).toMatch(/hasn't checked/);
  cleanup();
  show(healthy);
  expect(screen.getByRole("status").textContent).toMatch(/^No problems found. Checked on/);
});

test("explains each finding as plain text, and hides one on request", async () => {
  const calls = core();
  const role = "<b>editor</b>";
  const onShowTasks = vi.fn();
  const findings = [
    problem({ check: "open_registration", role }),
    { finding: late, level: "advice" as const, ignored: false },
    problem({ check: "errors_shown" }, true),
  ];
  show({ ...healthy, findings }, { onShowTasks });
  expect(screen.getByRole("status").textContent).toMatch(/^2 findings/);
  const list = within(screen.getByRole("list", { name: "Findings" }));
  expect(list.getByText(`Anyone can register as ${role}`)).toBeTruthy();
  expect(list.queryByText(/error messages/)).toBeNull();
  fireEvent.click(list.getByRole("button", { name: "Show tasks" }));
  expect(onShowTasks).toHaveBeenCalled();

  fireEvent.click(list.getByRole("button", { name: /^Ignore: 2 scheduled tasks are late/ }));
  await waitFor(() =>
    expect(calls).toContainEqual([
      "health_ignore",
      { site: "site-1", check: "late_tasks", ignored: true },
    ]),
  );
  await waitFor(() =>
    expect(screen.getByText("Show again").closest("button")?.disabled).toBe(false),
  );
  fireEvent.click(screen.getByText("Show again"));
  await waitFor(() =>
    expect(calls).toContainEqual([
      "health_ignore",
      { site: "site-1", check: "errors_shown", ignored: false },
    ]),
  );
});

test("says why it can't tell", () => {
  core();
  const unknown: HealthView["unknown"] = ["https", "certificate", "public_log"];
  const lines = () => screen.getAllByRole("listitem", { hidden: true }).map((li) => li.textContent);
  show({ ...healthy, unknown, has_settings: false }, { reader: undefined });
  expect(lines()).toEqual([
    "HTTPS in WordPress's addresses: it needs SSH or the agent",
    "Certificate: the website gave no clear answer",
    "Access to the error log: WPKeep doesn't know if there is one",
  ]);
  cleanup();
  // The permissions of an agent never change.
  show({ ...healthy, unknown, has_settings: false }, { reader: "agent" });
  expect(lines()[0]).toMatch(/Remove the agent and add it again/);
  cleanup();
  const problem = "The server didn't answer.";
  show({ ...healthy, unknown, has_settings: false, has_outside: false, problem });
  expect(lines()).toEqual([
    `HTTPS in WordPress's addresses: ${problem}`,
    "Certificate: the website didn't answer WPKeep",
    "Access to the error log: the website didn't answer WPKeep",
  ]);
});

test("checks again, can be stopped, and shows a failure", async () => {
  let fail = (_: unknown) => {};
  const calls = core({ health_check: () => new Promise((_, reject) => (fail = reject)) });
  show(healthy);
  fireEvent.click(screen.getByRole("button", { name: "Check health" }));
  fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
  const request = (calls[0]?.[1] as { request: string }).request;
  expect(calls[1]).toEqual(["operation_cancel", { request }]);
  fail({ code: "CANCELLED", message: "The check was stopped.", action: null });
  expect((await screen.findByRole("alert")).textContent).toBe("The check was stopped.");
});

test("the list counts findings, and checks the other sites on request", async () => {
  const site = (id: string, kind: string): SiteView => ({
    id,
    name: id,
    url: `https://${id}.example.com`,
    environment: "production",
    linked_site: null,
    category: null,
    tags: [],
    found_address: null,
    paused: false,
    status: "ready",
    profiles: [
      {
        id: `profile of ${id}`,
        kind,
        enabled: true,
        has_credential: true,
        settings: {},
        state: "ok",
        last_error: null,
        problem: null,
        last_checked_at: null,
      },
    ],
  });
  let health = [{ ...healthy, findings: [problem({ check: "errors_shown" })] }];
  const calls = core({
    app_info: () => ({ name: "WPKeep", version: "1", connection_kinds: [], updates: false }),
    vault_status: () => "ready",
    site_list: () => [site("site-1", "ssh"), site("site-2", "sftp")],
    software_list: () => [],
    backup_overview: () => [],
    uptime_list: () => [],
    auto_updates_overview: () => [],
    health_list: () => health,
    health_check: () => {
      health = [...health, { ...healthy, site: "site-2", findings: [] }];
      void emit("health-changed");
    },
  });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Health 1" }));
  const cards = within(screen.getByRole("list", { name: "Found sites" }));
  expect(cards.getAllByRole("listitem")).toHaveLength(1);
  expect(cards.getByText("1 health problem")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Attention 1" })).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "Check 1 site" }));
  expect(await screen.findByRole("button", { name: "Check again" })).toBeTruthy();
  // SFTP can't read WordPress, so nothing else is asked.
  const checked = calls.filter(([command]) => command === "health_check");
  expect(checked.map(([, args]) => (args as { site: string }).site)).toEqual(["site-2"]);
  expect(calls.some(([command]) => command === "operation_run")).toBe(false);
});
