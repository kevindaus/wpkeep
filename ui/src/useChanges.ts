import { useRef, useState } from "react";

import { type Goal, isReached, steps, wayBack } from "./changes";
import {
  backupCancel,
  backupStart,
  backupWait,
  errorCode,
  errorMessage,
  onSiteUpdatesChanged,
  siteChange,
  siteUpdatesList,
  siteUpdatesStart,
  siteUpdatesStop,
  siteUpdatesWait,
} from "./core";
import type { UpdateItem } from "./generated/UpdateItem";
import type { UpdateRunView } from "./generated/UpdateRunView";
import type { SoftwareReader } from "./useSoftware";

const AT_ONCE = 3;

export interface Task {
  site: string;
  name: string;
  live: boolean;
  goal: Goal;
  note: string;
  /** Makes a backup first. Without one, the site stays as it is. */
  backsUp?: boolean;
}

export interface Row extends Task {
  state: "waiting" | "backing_up" | "working" | "done" | "failed" | "unsure" | "not_started";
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
    // The version is new before the database is, so it doesn't say enough.
    if (failure && "wordpress" in goal) return { state: "unsure", message: failure, problem };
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

/** Answers nothing if the backup is complete. */
async function backUp({ site, goal }: Task, onStart: (id: string) => void): Promise<Result | undefined> {
  const only = "backup" in goal;
  try {
    const id = await backupStart(site, !only);
    onStart(id);
    await backupWait(id);
    return undefined;
  } catch (problem) {
    if (errorCode(problem) === "CANCELLED") {
      return { state: "not_started", message: "The backup was cancelled." };
    }
    const message = errorMessage(problem);
    return { state: "failed", message: only ? message : `It couldn't be backed up. ${message}` };
  }
}

/** How the updates of one site ended. */
function ended({ stage, items, problem }: UpdateRunView): Result {
  const done = items.filter(({ state }) => state === "done").length;
  const bad = items.filter(({ state }) => state === "failed" || state === "unsure");
  if (stage === "done" && bad.length === 0) return { state: "done" };
  const message = [
    stage === "stopped" && "Stopped.",
    done > 0 && `${done} of ${items.length} updated.`,
    ...bad.map(({ label, message }) => `${label}: ${message}`),
    problem,
  ]
    .filter(Boolean)
    .join(" ");
  const changed = items.some(({ state }) => ["done", "unsure", "put_back"].includes(state));
  if (changed) return { state: "unsure", message };
  return { state: stage === "stopped" ? "not_started" : "failed", message };
}

/** What happens on the site right now. */
export function progress({ stage, items }: UpdateRunView): string | undefined {
  if (stage === "checking") return "Checking the site";
  if (stage === "backing_up") return "Backing up";
  const at = items.findIndex(({ state }) => state === "working");
  return items[at] && `${items[at].label}, ${at + 1} of ${items.length}`;
}

async function updateAll(
  site: string,
  items: UpdateItem[],
  onProgress: (message: string | undefined) => void,
): Promise<Result> {
  const listening = onSiteUpdatesChanged(() => {
    siteUpdatesList().then(
      (runs) => {
        const run = runs.find((run) => run.site === site);
        if (run) onProgress(progress(run));
      },
      // It goes on without the details.
      () => {},
    );
  });
  let started = false;
  try {
    await siteUpdatesStart(site, items);
    started = true;
    return ended(await siteUpdatesWait(site));
  } catch (problem) {
    return { state: started ? "unsure" : "failed", message: errorMessage(problem) };
  } finally {
    void listening.then((stop) => stop());
  }
}

/** One change on several sites, a few at a time. */
export function useChanges(read: SoftwareReader["read"]) {
  const [rows, setRows] = useState<Row[]>([]);
  const waiting = useRef<Task[]>([]);
  /** The backups that run now. */
  const backups = useRef(new Set<string>());
  /** The sites whose updates the core runs now. */
  const updating = useRef(new Set<string>());
  const stopped = useRef(false);
  const running = rows.some(({ state }) => ["waiting", "backing_up", "working"].includes(state));

  const set = (site: string, result: Partial<Row>) =>
    setRows((rows) => rows.map((row) => (row.site === site ? { ...row, ...result } : row)));

  async function start(tasks: Task[]) {
    if (running) return;
    waiting.current = [...tasks];
    stopped.current = false;
    setRows(tasks.map((task) => ({ ...task, state: "waiting" })));
    async function work() {
      for (let task = waiting.current.shift(); task; task = waiting.current.shift()) {
        const { site, goal } = task;
        if ("everything" in goal) {
          set(site, { state: "working" });
          updating.current.add(site);
          const result = await updateAll(site, goal.everything, (message) => {
            if (updating.current.has(site)) set(site, { message });
          });
          updating.current.delete(site);
          set(site, { message: undefined, ...result });
          continue;
        }
        if (task.backsUp) {
          set(task.site, { state: "backing_up" });
          let current = "";
          const problem = await backUp(task, (id) => {
            current = id;
            backups.current.add(id);
            // The user stopped it while it was starting.
            if (stopped.current) void backupCancel(id);
          });
          backups.current.delete(current);
          if (!problem && stopped.current && !("backup" in task.goal)) {
            set(task.site, { state: "not_started" });
            continue;
          }
          if (problem || "backup" in task.goal) {
            set(task.site, problem ?? { state: "done" });
            continue;
          }
        }
        set(task.site, { state: "working" });
        set(task.site, await change(task, read));
      }
    }
    await Promise.all(Array.from({ length: AT_ONCE }, work));
  }

  /** A change that was started is never left halfway. A backup can be. */
  function stop() {
    stopped.current = true;
    waiting.current = [];
    for (const id of backups.current) void backupCancel(id);
    for (const site of updating.current) void siteUpdatesStop(site);
    setRows((rows) =>
      rows.map((row) => (row.state === "waiting" ? { ...row, state: "not_started" } : row)),
    );
  }

  return { rows, running, start, stop, clear: () => setRows([]) };
}
