// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { App } from "./App";
import type { FileEntry } from "./generated/FileEntry";
import type { ProfileView } from "./generated/ProfileView";
import type { SiteView } from "./generated/SiteView";

afterEach(async () => {
  cleanup();
  await new Promise((resolve) => setTimeout(resolve));
  clearMocks();
  localStorage.clear();
});

const sftp: ProfileView = {
  id: "sftp-1",
  kind: "sftp",
  enabled: true,
  has_credential: true,
  settings: { user: "bakery", path: "/public_html" },
  state: "ok",
  last_error: null,
  problem: null,
  last_checked_at: null,
};
const siteWith = (environment: SiteView["environment"], ...profiles: ProfileView[]): SiteView => ({
  id: "site-1",
  name: "Bakery",
  url: "https://bakery.example.com",
  environment,
  linked_site: null,
  category: null,
  tags: [],
  found_address: null,
  paused: false,
  status: "ready",
  profiles,
});
const entry = (name: string, more: Partial<FileEntry> = {}): FileEntry => ({
  name,
  is_exact_name: true,
  kind: "file",
  size: 1200,
  modified: 1_700_000_000,
  rights: 0o644,
  link: null,
  ...more,
});
const chosen = (name: string, is_file = true) => ({ id: `id-${name}`, name, size: 2000, is_file });

type Args = Record<string, unknown>;
type Answers = Record<string, (args: Args) => unknown>;
interface Run {
  operation: string;
  input: Args;
}

const fail = (code: string, message: string) => {
  throw { code, message, action: null };
};

/** Opens a site and its files. `run` answers operations other than lists. */
async function open(
  folders: Record<string, FileEntry[]>,
  answers: Answers = {},
  site: SiteView = siteWith("staging", sftp),
  run: (run: Run) => unknown = () => ({}),
) {
  const calls: [string, Args][] = [];
  const standard: Answers = {
    app_info: () => ({
      name: "WPKeep",
      version: "1.2.3",
      connection_kinds: ["ssh", "sftp", "agent"],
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
    operation_confirm: () => "token",
    operation_run: (args) => {
      const { operation, input } = args as unknown as Run;
      if (operation !== "files.list") return { result: run({ operation, input }) };
      const entries = folders[input.path as string];
      if (!entries) fail("PERMISSION_DENIED", "This account may not read this file or folder.");
      return { result: { entries, has_more: false } };
    },
  };
  mockIPC(
    (command, args) => {
      calls.push([command, args as Args]);
      return { ...standard, ...answers }[command]?.(args as Args) ?? null;
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.doubleClick(await screen.findByRole("button", { name: /^Bakery/ }));
  const sent = (command: string) =>
    calls.filter(([name]) => name === command).map(([, args]) => args);
  const ran = (operation: string) =>
    sent("operation_run").filter((args) => args.operation === operation);
  return { sent, ran };
}

const press = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const find = (name: string | RegExp) => screen.findByRole("button", { name });
const drop = (...files: unknown[]) => act(() => emit("files-dropped", files));

const top = {
  "": [
    entry("index.php"),
    entry("wp-content", { kind: "folder", size: 4096 }),
    entry("logs", { kind: "link", link: { target: "/var/log", leads: "outside" } }),
    entry("caf\u{fffd}.txt", { is_exact_name: false }),
  ],
  "wp-content": [entry("uploads", { kind: "folder" })],
};

test("goes through the folders and never out of the site", async () => {
  const { ran } = await open(top);
  expect(ran("files.list")).toEqual([]);
  press("Show files");
  await find("wp-content");
  const names = screen.getAllByRole("row").map((row) => row.querySelector(".file-name")?.textContent);
  expect(names).toEqual([undefined, "wp-content", "caf\u{fffd}.txt", "index.php", "logs"]);
  expect(screen.getAllByText("1 KB")).toHaveLength(2);
  // Neither the link out nor the name that isn't text can be opened.
  expect(screen.queryByRole("button", { name: "logs" })).toBeNull();
  expect(screen.getByText("Link out of the site's folder, to /var/log")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /caf/ })).toBeNull();

  press("wp-content");
  press((await screen.findByRole("button", { name: "uploads" })).textContent ?? "");
  expect(await screen.findByText(/may not read this file/)).toBeTruthy();
  press("Site folder");
  await find("Download index.php");
  expect(ran("files.list").map(({ input }) => (input as Args).path)).toEqual([
    "",
    "wp-content",
    "wp-content/uploads",
    "",
  ]);
});

test("makes, renames and deletes, and asks before deleting", async () => {
  let withoutCopy = false;
  const { ran, sent } = await open(top, {}, undefined, ({ operation, input }) => {
    if (operation === "files.delete" && !input.without_copy) {
      withoutCopy = true;
      fail("CONFIRMATION_REQUIRED", "This is larger than 200 MB.");
    }
    return {};
  });
  press("Show files");
  press(await find("wp-content").then(() => "New folder"));
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "media" } });
  press("Make folder");
  await waitFor(() => expect(ran("files.make_folder")).toHaveLength(1));
  expect(ran("files.make_folder")[0]).toMatchObject({
    input: { path: "media" },
    confirmation: "token",
  });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Make folder" })).toBeNull());

  press("Rename or move index.php");
  const place = screen.getByLabelText<HTMLInputElement>("Name and place, from the site's folder");
  expect(place.value).toBe("index.php");
  fireEvent.change(place, { target: { value: "/wp-content/old.php" } });
  press("Save");
  await waitFor(() =>
    expect(ran("files.move")[0]?.input).toEqual({ from: "index.php", to: "wp-content/old.php" }),
  );

  press("Delete wp-content");
  expect(screen.getByText(/Everything in this folder goes too/)).toBeTruthy();
  expect(ran("files.delete")).toEqual([]);
  press("Delete");
  press(await find("Delete without a copy").then(() => "Delete without a copy"));
  await waitFor(() => expect(ran("files.delete")).toHaveLength(2));
  expect(withoutCopy).toBe(true);
  expect(ran("files.delete")[1]?.input).toEqual({ path: "wp-content", without_copy: true });
  await waitFor(() =>
    expect(screen.queryByRole("group", { name: "Delete wp-content" })).toBeNull(),
  );
  expect(sent("operation_confirm")).toHaveLength(4);
});

test("uploads two files at a time and shows how far they are", async () => {
  const ends: (() => void)[] = [];
  const { sent } = await open(top, {
    files_choose: () => [chosen("a.jpg"), chosen("b.jpg"), chosen("c.jpg")],
    file_upload: () => new Promise<void>((resolve) => ends.push(resolve)),
  });
  press("Show files");
  await find("wp-content");
  press("Upload");
  const list = within(await screen.findByRole("region", { name: "Transfers" }));
  await waitFor(() => expect(sent("file_upload")).toHaveLength(2));
  expect(list.getByText("Waiting…")).toBeTruthy();
  expect(sent("file_upload")[0]).toMatchObject({
    site: "site-1",
    file: "id-a.jpg",
    input: { path: "a.jpg", replace: false, without_copy: false },
  });

  const { request } = sent("file_upload")[0] as { request: string };
  await act(() => emit("transfer-progress", { request, done: 500, total: 2000 }));
  expect(list.getByText("500 bytes of 2 KB")).toBeTruthy();
  press("Cancel b.jpg");
  expect(sent("operation_cancel")).toEqual([{ request: sent("file_upload")[1]?.request }]);
  ends[0]?.();
  expect(await list.findByText("Uploaded")).toBeTruthy();
  await waitFor(() => expect(sent("file_upload")).toHaveLength(3));
  press("Clear finished");
  expect(list.queryByText("Uploaded")).toBeNull();
});

test("asks before a file is replaced, also if it appeared meanwhile", async () => {
  const { sent } = await open(top, {
    file_upload: ({ input }) =>
      (input as Args).replace || fail("FILE_CHANGED", "There is already something with this name."),
  });
  press("Show files");
  await find("wp-content");
  await drop(chosen("index.php"), chosen("new.php"), chosen("photos", false), chosen("wp-content"));
  expect(screen.getByText(/index.php is there already/)).toBeTruthy();
  expect(screen.getByText(/can't upload photos, wp-content/)).toBeTruthy();
  expect(sent("file_upload")).toEqual([]);
  press("Upload and replace");
  await waitFor(() => expect(sent("file_upload")).toHaveLength(2));
  expect(sent("files_forget")).toEqual([{ files: ["id-photos", "id-wp-content"] }]);
  expect(sent("file_upload").map(({ input }) => (input as Args).replace)).toEqual([true, false]);

  press(await find("Replace it: new.php").then(() => "Replace it: new.php"));
  await waitFor(() => expect(sent("file_upload")).toHaveLength(3));
  expect(sent("file_upload")[2]).toMatchObject({
    file: "id-new.php",
    input: { path: "new.php", replace: true, without_copy: false },
  });
});

test("a live site changes only after a question", async () => {
  const { sent } = await open(top, {}, siteWith("production", sftp));
  press("Show files");
  await find("wp-content");
  await drop(chosen("a.jpg"));
  expect(screen.getByText(/This is a live site/)).toBeTruthy();
  expect(sent("file_upload")).toEqual([]);
  press("Cancel");
  expect(sent("files_forget")).toEqual([{ files: ["id-a.jpg"] }]);
});

test("downloads a file, or nothing if no place was chosen", async () => {
  let answer = false;
  const { sent } = await open(top, { file_download: () => answer });
  press("Show files");
  await find("wp-content");
  press("Download index.php");
  await waitFor(() => expect(sent("file_download")).toHaveLength(1));
  await waitFor(() => expect(screen.queryByRole("region", { name: "Transfers" })).toBeNull());
  answer = true;
  press("Download index.php");
  expect(await screen.findByText("Downloaded")).toBeTruthy();
});

test("root only looks and downloads", async () => {
  const root = { ...sftp, settings: { ...sftp.settings, user: "root" } };
  const { sent } = await open(top, {}, siteWith("staging", root));
  press("Show files");
  await find("Download index.php");
  expect(screen.queryByRole("button", { name: "Upload" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Delete index.php" })).toBeNull();
  await drop(chosen("a.jpg"));
  expect(sent("file_upload")).toEqual([]);
});

test("a site with SSH turns files on with the same login", async () => {
  const { sent } = await open(top, {}, {
    ...siteWith("staging", { ...sftp, id: "ssh-1", kind: "ssh" }),
    status: "action_needed",
  });
  press("Turn on files");
  await waitFor(() => expect(sent("sftp_like_ssh")).toEqual([{ site: "site-1" }]));
});

/** Answers reads and writes from `files`, as the core would. */
function disk(files: Record<string, string>) {
  const hash = (text: string) => `hash of ${text}`;
  return ({ operation, input }: Run) => {
    const path = input.path as string;
    const now = files[path];
    if (operation === "files.read" && path === "wp-config.php") {
      fail("CONFIRMATION_REQUIRED", "This file can hold passwords or keys.");
    }
    if (operation.startsWith("files.read")) {
      if (now === undefined) fail("FILESYSTEM_ERROR", "This file or folder isn't there.");
      return { text: now, hash: hash(now ?? "") };
    }
    if (operation !== "files.write") return {};
    if ((now === undefined ? null : hash(now)) !== input.opened) {
      fail("FILE_CHANGED", "Someone else changed this file meanwhile.");
    }
    files[path] = input.text as string;
    return { hash: hash(input.text as string), old: now === undefined ? null : "old-1" };
  };
}
const old = (more: Args = {}) => ({
  id: "old-1",
  path: "index.php",
  change: "replaced",
  kept_at: "2026-12-30T10:00:00Z",
  entries: 1,
  size: 12,
  ...more,
});
const looked = (state: string, problem: string | null = null) => ({
  site: "site-1",
  state,
  problem,
  since: "2026-12-31T10:00:00Z",
  checked_at: "2026-12-31T10:00:00Z",
});
const field = (path: string) => screen.findByLabelText<HTMLTextAreaElement>(`Text of ${path}`);
const type = (area: HTMLElement, value: string) => fireEvent.change(area, { target: { value } });

test("a bad edit is noticed and put back", async () => {
  const files = { "index.php": "<?php\r\n// old\r\n" };
  const { ran } = await open(
    top,
    {
      uptime_check_change: () =>
        ran("files.put_back").length > 0
          ? looked("up")
          : looked("down", "Visitors see an error (error 500)."),
      old_files_list: () => [old({ id: "other" }), old({ path: "real/index.php" })],
    },
    undefined,
    disk(files),
  );
  press("Show files");
  press((await find("index.php")).textContent ?? "");
  const area = await field("index.php");
  expect(area.value).toBe("<?php\n// old\n");
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);
  type(area, "<?php\n// new\n");
  press("Save");
  // The file keeps its line endings.
  await waitFor(() => expect(files["index.php"]).toBe("<?php\r\n// new\r\n"));
  expect(await screen.findByText(/doesn't work now. Visitors see an error/)).toBeTruthy();
  press("Put the old version back");
  expect(await screen.findByText(/WPKeep keeps the version that is there now/)).toBeTruthy();
  press("Put back");
  await waitFor(() =>
    expect(ran("files.put_back")[0]?.input).toEqual({
      old: "old-1",
      path: "real/index.php",
      replace: true,
      without_copy: false,
    }),
  );
  expect(await screen.findByText(/The old version is back. The home page still works/)).toBeTruthy();
});

test("newer work of someone else is replaced only when asked", async () => {
  const files: Record<string, string> = { "index.php": "one" };
  const { ran, sent } = await open(
    { "": [entry("index.php"), entry("notes.txt")] },
    { uptime_check_change: () => looked("up") },
    undefined,
    disk(files),
  );
  press("Show files");
  press((await find("index.php")).textContent ?? "");
  type(await field("index.php"), "mine");
  files["index.php"] = "theirs";
  press("Save");
  expect(await screen.findByText(/Someone changed this file/)).toBeTruthy();
  expect(files["index.php"]).toBe("theirs");
  press("Replace it with my version");
  await waitFor(() => expect(files["index.php"]).toBe("mine"));
  expect(ran("files.write")[1]?.input).toMatchObject({ opened: "hash of theirs" });
  expect(await screen.findByText(/The home page still works/)).toBeTruthy();

  // The answer got lost, but the text had arrived.
  type(await field("index.php"), "again");
  files["index.php"] = "again";
  press("Save");
  expect(await screen.findByText(/Saved/)).toBeTruthy();
  expect(screen.queryByText(/Someone changed this file/)).toBeNull();

  delete files["index.php"];
  type(await field("index.php"), "new");
  await waitFor(() =>
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(false),
  );
  press("Save");
  press((await find("Save it as a new file")).textContent ?? "");
  await waitFor(() => expect(files["index.php"]).toBe("new"));

  // A text that can't stop the site isn't followed by a check.
  const checks = sent("uptime_check_change").length;
  await waitFor(() => expect(checks).toBe(3));
});

test("a file with passwords and a live site each need a yes", async () => {
  const files = { "wp-config.php": "secret" };
  const { ran } = await open(
    { "": [entry("wp-config.php")] },
    { uptime_check_change: () => looked("up") },
    siteWith("production", sftp),
    disk(files),
  );
  press("Show files");
  press((await find("wp-config.php")).textContent ?? "");
  press((await find("Show it anyway")).textContent ?? "");
  type(await field("wp-config.php"), "changed");
  expect(ran("files.read_private")).toHaveLength(1);
  press("Save");
  expect(screen.getByText(/Bakery is a live site/)).toBeTruthy();
  expect(ran("files.write")).toEqual([]);
  press("Save to the live site");
  await waitFor(() => expect(files["wp-config.php"]).toBe("changed"));
});

test("a text that isn't saved doesn't get lost with its tab", async () => {
  await open(top, {}, undefined, disk({ "index.php": "one" }));
  press("Show files");
  press((await find("index.php")).textContent ?? "");
  const area = await field("index.php");
  type(area, "two");
  press("Close Bakery");
  expect(screen.getByText("Your changes to this file aren't saved.")).toBeTruthy();
  press("Keep editing");
  expect(area.value).toBe("two");
  press("Close file");
  press("Discard them");
  await find("Download index.php");
  press("Close Bakery");
  await waitFor(() => expect(screen.queryByRole("region", { name: "Files" })).toBeNull());
});

test("what was deleted comes back, and replaces nothing without a yes", async () => {
  const { ran } = await open(
    top,
    {
      old_files_list: () => [
        old({ path: "wp-content/plugins/shop", change: "deleted", entries: 4 }),
        old({ id: "old-2", path: "a.txt", change: "deleted" }),
      ],
      uptime_check_change: () => looked("unclear", "This computer seems to be offline."),
    },
    undefined,
    ({ operation, input }) => {
      if (operation === "files.put_back" && input.old === "old-2" && !input.replace) {
        fail("FILE_CHANGED", "There is already something with this name.");
      }
      return { old: null };
    },
  );
  press("Show files");
  await find("wp-content");
  press("Old versions");
  expect(await screen.findByText("Folder with 3 items")).toBeTruthy();
  press(/^Put back wp-content.plugins.shop/);
  press("Put back");
  expect(await screen.findByText(/shop is back. WPKeep couldn't tell/)).toBeTruthy();

  press(/^Put back a.txt/);
  expect(screen.getByText("Nothing on the site is replaced.")).toBeTruthy();
  press("Put back");
  press((await find("Replace what is there")).textContent ?? "");
  expect(await screen.findByText("a.txt is back.")).toBeTruthy();
  expect(ran("files.put_back").map(({ input }) => (input as Args).replace)).toEqual([
    false,
    false,
    true,
  ]);
  press("Back to the files");
  await find("Upload");
});

test("root can read a file but not change it", async () => {
  const root = { ...sftp, settings: { ...sftp.settings, user: "root" } };
  await open(top, {}, siteWith("staging", root), disk({ "index.php": "one" }));
  press("Show files");
  press((await find("index.php")).textContent ?? "");
  expect((await field("index.php")).readOnly).toBe(true);
  expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
});
