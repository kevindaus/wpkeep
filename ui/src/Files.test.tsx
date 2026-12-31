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
    uptime_list: () => [],
    backup_list: () => [],
    backup_overview: () => [],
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
