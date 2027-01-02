// Runs inside the Claude app and passes its questions to WPKeep, if that is
// open. It decides nothing and holds no secret. What Claude may see is decided
// in WPKeep (src-tauri/src/claude.rs).

import { createHash } from "node:crypto";
import { connect } from "node:net";
import { homedir } from "node:os";
import { posix, win32 } from "node:path";

import { type CallToolResult, Server } from "@modelcontextprotocol/server";

import tools from "./tools.json";

/** Must be the same as EXTENSION in WPKeep. */
const EXTENSION = 1;
const APP = "app.wpkeep.desktop";
/** WPKeep gives up sooner when it reads sites. */
const LONGEST_ANSWER = 4 * 60_000;
const LARGEST_ANSWER = 16 * 1024 * 1024;

const CLOSED =
  "Claude can't reach WPKeep. Either WPKeep isn't open on this computer, or its connection to Claude is switched off in its settings.";

/** Where WPKeep listens, unless told otherwise. */
export function usualAddress(
  platform: NodeJS.Platform = process.platform,
  env: NodeJS.ProcessEnv = process.env,
  home: string = homedir(),
): string {
  if (platform === "win32") {
    const folder = win32.join(
      env.APPDATA ?? win32.join(home, "AppData", "Roaming"),
      APP,
    );
    const plain = folder.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
    const name = createHash("sha256").update(plain).digest("hex").slice(0, 32);
    return `\\\\.\\pipe\\wpkeep-claude-${name}`;
  }
  const data =
    platform === "darwin"
      ? posix.join(home, "Library", "Application Support")
      : env.XDG_DATA_HOME || posix.join(home, ".local", "share");
  return posix.join(data, APP, "claude", "wpkeep.sock");
}

/** One connection carries one question and its answer. */
function ask(address: string, question: object): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const socket = connect(address);
    const parts: Buffer[] = [];
    let size = 0;
    socket.setTimeout(LONGEST_ANSWER, () =>
      socket.destroy(new Error("no answer")),
    );
    socket.on("connect", () => socket.write(`${JSON.stringify(question)}\n`));
    socket.on("data", (part) => {
      size += part.length;
      if (size > LARGEST_ANSWER) {
        socket.destroy(new Error("too large"));
        return;
      }
      parts.push(part);
      if (part.at(-1) === 0x0a) {
        socket.end();
        try {
          resolve(JSON.parse(Buffer.concat(parts).toString("utf8")));
        } catch (error) {
          reject(error);
        }
      }
    });
    socket.on("error", reject);
    socket.on("close", () => reject(new Error("closed")));
  });
}

function says(text: string, isError: boolean): CallToolResult {
  return { content: [{ type: "text", text }], isError };
}

export async function callTool(
  address: string,
  tool: string,
  args: unknown,
): Promise<CallToolResult> {
  let answer: unknown;
  try {
    answer = await ask(address, {
      extension: EXTENSION,
      tool,
      arguments: args ?? {},
    });
  } catch {
    return says(CLOSED, true);
  }
  if (typeof answer === "object" && answer !== null) {
    if ("result" in answer) return says(JSON.stringify(answer.result), false);
    if ("problem" in answer) return says(String(answer.problem), true);
  }
  return says("WPKeep gave an answer that its extension doesn't know.", true);
}

/** Lists the tools even while WPKeep is closed, so that Claude can say why
 * they don't work. */
export function server(address: string): Server {
  const mcp = new Server(
    { name: "wpkeep", title: "WPKeep", version: "0.1.0" },
    { capabilities: { tools: {} } },
  );
  mcp.setRequestHandler("tools/list", () => ({
    tools: tools as never,
  }));
  mcp.setRequestHandler("tools/call", ({ params }) =>
    callTool(address, params.name, params.arguments),
  );
  return mcp;
}
