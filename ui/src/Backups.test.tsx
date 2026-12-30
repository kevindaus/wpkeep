// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { Backups } from "./Backups";
import type { BackupView } from "./generated/BackupView";
import { BackupSettings } from "./BackupSettings";
import type { BackupSettingsView } from "./generated/BackupSettingsView";
import { duration, size } from "./words";

afterEach(async () => {
  cleanup();
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
});

const backup: BackupView = {
  id: "one",
  started_by: "hand",
  scope: "content",
  state: "complete",
  problem: null,
  started_at: "2026-12-30T04:00:00Z",
  ended_at: "2026-12-30T04:02:05Z",
  size: 1_250_000,
  files: 321,
  links: 0,
  changed_files: 0,
  wordpress_version: "7.0",
  plugins: 4,
  is_kept: false,
  is_missing: false,
  progress: null,
};

type Answers = Record<string, (args: Record<string, unknown>) => unknown>;

const settings: BackupSettingsView = {
  settings: {
    scope: "content",
    leave_out: ["cache"],
    leave_out_tables: [],
    schedule: { every: "never" },
    before_update: true,
    keep: 7,
  },
  is_own: false,
  folder: "/data/backups",
  is_usual_folder: true,
  used: 3_000_000,
  free: 90_000_000_000,
};

function show(answers: Answers, canBackUp = true, forAll = false) {
  const calls: [string, unknown][] = [];
  const standard: Answers = {
    backup_list: () => [],
    backup_settings: () => settings,
    recovery_code: () => ({ code: "AAAA-BBBB", is_saved: true }),
  };
  mockIPC(
    (command, args) => {
      calls.push([command, args]);
      return { ...standard, ...answers }[command]?.(args as Record<string, unknown>) ?? null;
    },
    { shouldMockEvents: true },
  );
  render(
    forAll ? <BackupSettings onClose={() => calls.push(["closed", null])} /> : (
      <Backups site="site-1" canBackUp={canBackUp} />
    ),
  );
  return calls;
}

const button = (name: string) => screen.findByRole("button", { name });
const called = (calls: [string, unknown][], command: string) =>
  calls.filter(([name]) => name === command).map(([, args]) => args);

test("the first backup starts only once the recovery code is saved", async () => {
  let isSaved = false;
  const calls = show({
    recovery_code: () => ({ code: "AAAA-BBBB", is_saved: isSaved }),
    recovery_code_saved: () => void (isSaved = true),
  });
  await screen.findByText("This site has no backup yet.");
  fireEvent.click(await button("Back up now"));
  await screen.findByText("AAAA-BBBB");
  expect(called(calls, "backup_start")).toEqual([]);

  fireEvent.click(await button("I saved it, back up now"));
  await waitFor(() => expect(called(calls, "backup_start")).toEqual([{ site: "site-1", beforeUpdate: false }]));
  expect(screen.queryByText("AAAA-BBBB")).toBeNull();

  // From now on, one click is enough.
  await waitFor(async () => expect(await button("Back up now")).toHaveProperty("disabled", false));
  fireEvent.click(await button("Back up now"));
  await waitFor(() => expect(called(calls, "backup_start")).toHaveLength(2));
});

test("a running backup shows how far it is and can be cancelled", async () => {
  let list: BackupView[] = [
    {
      ...backup,
      id: "two",
      state: "running",
      ended_at: null,
      progress: { stage: "copying", done: 5_000_000, total: 20_000_000 },
    },
    backup,
  ];
  const calls = show({ backup_list: () => list });
  await screen.findByText("Copied 5 MB of about 20 MB…");
  fireEvent.click(await button("Cancel backup"));
  await waitFor(() => expect(called(calls, "backup_cancel")).toEqual([{ backup: "two" }]));

  list = [{ ...list[0]!, state: "failed", progress: null, problem: "No room." }, backup];
  await emit("backups-changed");
  await screen.findByText("No room.");
  // A failure doesn't hide the backup that works.
  expect(screen.getByRole("status").textContent).toContain("Last good backup");
  expect(screen.getByText("Complete and checked")).toBeDefined();
});

test("deleting and saving an open copy ask first", async () => {
  const calls = show({ backup_list: () => [backup], backup_save_copy: () => true });
  const row = await screen.findByRole("listitem");
  expect(within(row).getByText(/321 files, WordPress 7.0, 4 plugins/)).toBeDefined();
  const choose = async (name: string) => {
    fireEvent.click(within(row).getByRole("button", { name: /Actions for/ }));
    fireEvent.click(await button(name));
  };

  await choose("Delete");
  await screen.findByText(/last good backup\./);
  fireEvent.click(await button("Cancel"));
  expect(called(calls, "backup_delete")).toEqual([]);
  await choose("Delete");
  fireEvent.click(await button("Delete backup"));
  await waitFor(() => expect(called(calls, "backup_delete")).toEqual([{ backup: "one" }]));

  await choose("Save as ZIP");
  await screen.findByText(/isn't\s+encrypted/);
  fireEvent.click(await button("Choose where to save"));
  await waitFor(() => expect(called(calls, "backup_save_copy")).toHaveLength(1));

  await choose("Keep forever");
  await waitFor(() =>
    expect(called(calls, "backup_keep")).toEqual([{ backup: "one", keep: true }]),
  );
});

test("a lost key comes back with the code", async () => {
  let isLost = true;
  const calls = show({
    recovery_code: () => {
      if (isLost) throw { code: "CREDENTIAL_UNREADABLE", message: "The key is gone.", action: null };
      return { code: "AAAA-BBBB", is_saved: true };
    },
    recovery_code_enter: () => void (isLost = false),
  });
  await screen.findByText("This site has no backup yet.");
  fireEvent.click(await button("Back up now"));
  await screen.findByText("The key is gone.");
  fireEvent.change(screen.getByLabelText("Recovery code", { selector: "input" }), {
    target: { value: "aaaa bbbb" },
  });
  fireEvent.click(await button("Use this code"));
  await waitFor(() => expect(called(calls, "backup_start")).toHaveLength(1));
  expect(called(calls, "recovery_code_enter")).toEqual([{ code: "aaaa bbbb" }]);
});

test("a site that isn't connected can't be backed up, and its history stays", async () => {
  show({ backup_list: () => [{ ...backup, is_missing: true }] }, false);
  await screen.findByText("File missing");
  expect(await button("Back up now")).toHaveProperty("disabled", true);
  expect(screen.getByRole("status").textContent).toBe("This site has no backup yet.");
});

test("sizes and times are easy to read", () => {
  expect([0, 999, 1500, 1_250_000, 340_000_000_000].map(size)).toEqual([
    "0 bytes",
    "999 bytes",
    "2 KB",
    "1.3 MB",
    "340 GB",
  ]);
  const from = "2026-12-30T00:00:00Z";
  expect(duration(from, "2026-12-30T00:00:00Z")).toBe("1 second");
  expect(duration(from, "2026-12-30T00:02:05Z")).toBe("2 minutes");
  expect(duration(from, "2026-12-30T01:01:00Z")).toBe("1 hour 1 minute");
});

const pick = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

test("a schedule for all sites needs a saved code first", async () => {
  let isSaved = false;
  const calls = show(
    {
      recovery_code: () => ({ code: "AAAA-BBBB", is_saved: isSaved }),
      recovery_code_saved: () => void (isSaved = true),
    },
    true,
    true,
  );
  await screen.findByText(/All backups take 3 MB on this computer, and 90 GB is free/);
  expect(screen.queryByLabelText("Time")).toBeNull();
  pick("When", "week");
  pick("Day", "2");
  pick("Time", "21:30");
  fireEvent.click(screen.getByLabelText(/^Also before WPKeep updates/));
  pick("How many to keep for each site", "3");
  pick("Folders inside wp-content, one on each line", " /cache/ \n\nold copies\n");
  pick("Tables of the database, one on each line", "*_logs");
  fireEvent.click(await button("Save settings"));

  await screen.findByText("AAAA-BBBB");
  expect(called(calls, "backup_settings_save")).toEqual([]);
  fireEvent.click(await button("I saved it"));
  await waitFor(() => expect(called(calls, "closed")).toHaveLength(1));
  expect(called(calls, "backup_settings_save")).toEqual([
    {
      site: undefined,
      settings: {
        scope: "content",
        leave_out: ["cache", "old copies"],
        leave_out_tables: ["*_logs"],
        schedule: { every: "week", day: 2, at: 1290 },
        before_update: false,
        keep: 3,
      },
    },
  ]);
});

test("a site can have its own settings and give them up again", async () => {
  let view: BackupSettingsView = {
    ...settings,
    settings: { ...settings.settings, schedule: { every: "day", at: 125 } },
  };
  const calls = show({ backup_settings: () => view });
  await screen.findByText(/Backed up every day at 02:05/);
  const open = async () => {
    fireEvent.click(await button("More about backups"));
    fireEvent.click(await button("Backup settings"));
    await screen.findByLabelText("Settings");
  };
  await open();
  expect(screen.queryByLabelText("What to copy")).toBeNull();
  pick("Settings", "own");
  pick("What to copy", "database");
  fireEvent.click(await button("Save settings"));
  await waitFor(() => expect(called(calls, "backup_settings_save")).toHaveLength(1));
  expect(called(calls, "backup_settings_save")[0]).toMatchObject({
    site: "site-1",
    settings: { scope: "database", schedule: { every: "day", at: 125 } },
  });

  view = { ...view, is_own: true, free: null };
  await waitFor(() => expect(screen.queryByLabelText("Settings")).toBeNull());
  await open();
  expect(screen.getByText(/This folder isn't there now/)).toBeDefined();
  pick("Settings", "shared");
  fireEvent.click(await button("Save settings"));
  await waitFor(() =>
    expect(called(calls, "backup_settings_share")).toEqual([{ site: "site-1" }]),
  );
});
