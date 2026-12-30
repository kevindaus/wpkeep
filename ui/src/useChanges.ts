import { useRef, useState } from "react";

import { type Goal, isReached, steps, wayBack } from "./changes";
import { errorCode, errorMessage, siteChange } from "./core";
import type { SoftwareReader } from "./useSoftware";

const AT_ONCE = 3;

export interface Task {
  site: string;
  name: string;
  live: boolean;
  goal: Goal;
  note: string;
}

export interface Row extends Task {
  state: "waiting" | "working" | "done" | "failed" | "unsure" | "not_started";
  message?: string;
  /** Why WordPress doesn't start any more. */
  problem?: string;
  back?: Goal;
}

type Result = Pick<Row, "state" | "message" | "problem" | "back">;

/** Changes one site, and reads it afterwards to see what is true. */
async function change({ site, goal }: Task, read: SoftwareReader["read"]): Promise<Result> {
  let before: string[] | undefined;
  let failure: string | undefined;
  try {
    for (const step of steps(goal)) {
      const answer = await siteChange(site, step);
      before ??= answer.before;
    }
  } catch (problem) {
    failure = errorMessage(problem);
    // Every other failure means that this step changed nothing.
    const safe = !["OUTCOME_UNKNOWN", "PARTIAL_FAILURE"].includes(errorCode(problem) ?? "");
    if (safe && !before) {
      // The site isn't as it was, so the list needs to catch up.
      if (errorCode(problem) === "INVALID_INPUT") {
        await read(site, crypto.randomUUID()).catch(() => {});
      }
      return { state: "failed", message: failure };
    }
  }
  try {
    const now = await read(site, crypto.randomUUID());
    const back = wayBack(goal, now, before);
    const problem = now.problem ?? undefined;
    if (isReached(goal, now)) return { state: "done", problem, back };
    const message = `${failure ?? "The site doesn't show the change."} ${
      back ? "A part of it happened." : "The site shows no finished change so far."
    }`;
    return { state: "unsure", message, problem, back };
  } catch (problem) {
    const start = failure ?? "The change was made.";
    const message = `${start} WPKeep couldn't read the site afterwards: ${errorMessage(problem)}`;
    return { state: "unsure", message };
  }
}

/** One change on several sites, a few at a time. */
export function useChanges(read: SoftwareReader["read"]) {
  const [rows, setRows] = useState<Row[]>([]);
  const waiting = useRef<Task[]>([]);
  const running = rows.some(({ state }) => state === "waiting" || state === "working");

  const set = (site: string, result: Partial<Row>) =>
    setRows((rows) => rows.map((row) => (row.site === site ? { ...row, ...result } : row)));

  async function start(tasks: Task[]) {
    if (running) return;
    waiting.current = [...tasks];
    setRows(tasks.map((task) => ({ ...task, state: "waiting" })));
    async function work() {
      for (let task = waiting.current.shift(); task; task = waiting.current.shift()) {
        set(task.site, { state: "working" });
        set(task.site, await change(task, read));
      }
    }
    await Promise.all(Array.from({ length: AT_ONCE }, work));
  }

  /** A site that was started is never left halfway. */
  function stop() {
    waiting.current = [];
    setRows((rows) =>
      rows.map((row) => (row.state === "waiting" ? { ...row, state: "not_started" } : row)),
    );
  }

  return { rows, running, start, stop, clear: () => setRows([]) };
}
