import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer, type Server } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { build } from "vite";
import { afterAll, afterEach, beforeAll, expect, test } from "vitest";

import { usualAddress } from "./relay";
import tools from "./tools.json";

const root = join(import.meta.dirname, "..");
const folder = mkdtempSync(join(tmpdir(), "wpkeep-claude-"));
const address =
  process.platform === "win32"
    ? `\\\\.\\pipe\\wpkeep-test-${process.pid}`
    : join(folder, "s");

let running: ChildProcess[] = [];
let wpkeep: Server | undefined;

beforeAll(async () => {
  await build({
    root,
    logLevel: "error",
    build: { outDir: join(folder, "dist"), emptyOutDir: true },
  });
});

afterEach(() => {
  for (const child of running) child.kill();
  running = [];
  wpkeep?.close();
  wpkeep = undefined;
});

afterAll(() => rmSync(folder, { recursive: true, force: true }));

/** Starts the built extension, as the Claude app does. */
function start() {
  const child = spawn(
    process.execPath,
    [join(folder, "dist", "relay.mjs"), address],
    { stdio: ["pipe", "pipe", "inherit"] },
  );
  running.push(child);
  const lines = createInterface({ input: child.stdout! })[
    Symbol.asyncIterator
  ]();
  let id = 0;
  return {
    send: (message: object) =>
      child.stdin!.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`),
    async request(method: string, params: object = {}) {
      this.send({ id: ++id, method, params });
      const { value } = await lines.next();
      const answer = JSON.parse(value as string);
      expect(answer.id).toBe(id);
      expect(answer.error).toBeUndefined();
      return answer.result;
    },
  };
}

/** Stands in for WPKeep. */
async function answerWith(answer: (question: unknown) => string) {
  wpkeep = createServer((socket) => {
    socket.on("error", () => {});
    createInterface({ input: socket }).once("line", (line) => {
      socket.end(answer(JSON.parse(line)));
    });
  });
  await new Promise<void>((ready) => wpkeep!.listen(address, ready));
}

async function startOlder() {
  const claude = start();
  const hello = await claude.request("initialize", {
    protocolVersion: "2025-06-18",
    capabilities: {},
    clientInfo: { name: "test", version: "1" },
  });
  expect(hello.protocolVersion).toBe("2025-06-18");
  claude.send({ method: "notifications/initialized" });
  return claude;
}

test("works with the older protocol, and when WPKeep opens later", async () => {
  const claude = await startOlder();
  expect((await claude.request("tools/list")).tools).toEqual(tools);

  const ask = () =>
    claude.request("tools/call", {
      name: "list_sites",
      arguments: { search: "ü" },
    });
  const closed = await ask();
  expect(closed.isError).toBe(true);
  expect(closed.content[0].text).toContain("isn't open");

  const questions: unknown[] = [];
  await answerWith((question) => {
    questions.push(question);
    return '{"result":{"total":1}}\n';
  });
  const open = await ask();
  expect(open.isError).toBe(false);
  expect(open.content).toEqual([{ type: "text", text: '{"total":1}' }]);
  expect(questions).toEqual([
    { extension: 1, tool: "list_sites", arguments: { search: "ü" } },
  ]);
});

test("works with the protocol of July 2026", async () => {
  await answerWith(() => '{"result":{"total":2}}\n');
  const claude = start();
  const _meta = {
    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
    "io.modelcontextprotocol/clientCapabilities": {},
    "io.modelcontextprotocol/clientInfo": { name: "test", version: "1" },
  };
  const about = await claude.request("server/discover", { _meta });
  expect(about.supportedVersions).toContain("2026-07-28");
  expect((await claude.request("tools/list", { _meta })).tools).toEqual(tools);
  const answer = await claude.request("tools/call", {
    _meta,
    name: "list_sites",
    arguments: {},
  });
  expect(answer.content[0].text).toBe('{"total":2}');
});

test("passes on why WPKeep refuses, and survives odd answers", async () => {
  const claude = await startOlder();
  const answers = ['{"problem":"It is locked."}\n', "nonsense\n", "", "7\n"];
  await answerWith(() => answers.shift()!);
  for (const says of ["It is locked.", "can't reach", "can't reach", "doesn't know"]) {
    const answer = await claude.request("tools/call", {
      name: "get_site",
      arguments: {},
    });
    expect(answer.isError).toBe(true);
    expect(answer.content[0].text).toContain(says);
  }
});

test("finds WPKeep's folder on each system", () => {
  expect(usualAddress("darwin", {}, "/Users/k")).toBe(
    "/Users/k/Library/Application Support/app.wpkeep.desktop/claude/wpkeep.sock",
  );
  expect(usualAddress("linux", {}, "/home/k")).toBe(
    "/home/k/.local/share/app.wpkeep.desktop/claude/wpkeep.sock",
  );
  // The same example is in src-tauri/src/claude/door.rs.
  expect(
    usualAddress("win32", { APPDATA: "C:\\Users\\Kim\\AppData\\Roaming" }, ""),
  ).toBe(
    "\\\\.\\pipe\\wpkeep-claude-a69f3f80523d46ee7a1d29de69f0a185",
  );
});

test("the Claude app shows the same tools before installing", () => {
  const manifest = JSON.parse(
    readFileSync(join(root, "public", "manifest.json"), "utf8"),
  );
  expect(manifest.tools).toEqual(
    tools.map(({ name, title }) => ({ name, description: title })),
  );
});
