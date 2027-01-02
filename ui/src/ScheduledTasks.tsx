import { type RefObject, useEffect, useEffectEvent, useRef, useState } from "react";

import {
  cronLast,
  cronRun,
  cronServerLine,
  cronSettings,
  cronStatus,
  onCronChanged,
} from "./core";
import { CronSettings } from "./CronSettings";
import type { CronSettingsView } from "./generated/CronSettingsView";
import type { CronStatusOutput } from "./generated/CronStatusOutput";
import type { CronView } from "./generated/CronView";
import { Icon } from "./Icon";
import { ErrorNote, Warning } from "./Note";
import { useAction } from "./useAction";
import { count, duration, interval } from "./words";

/** WordPress often goes on with its tasks after it has answered. */
const READ_AGAIN_AFTER = 3000;
const MOST_SHOWN = 10;

const when = (time: string) => new Date(time).toLocaleString();

function lastRun({ state, asked_at }: CronView): string {
  if (state === "working") {
    return `WordPress was still running tasks when WPKeep stopped waiting, at ${when(asked_at)}.`;
  }
  if (state === "ran") {
    return `WPKeep last ran the tasks over SSH, at ${when(asked_at)}, because the site's address refused it.`;
  }
  if (state === "locked") {
    return `WordPress was already running tasks, or a task had just crashed, when WPKeep tried at ${when(asked_at)}.`;
  }
  return `WPKeep last asked this site to run its tasks at ${when(asked_at)}.`;
}

interface Props {
  site: string;
  name: string;
  isLive: boolean;
  isPaused: boolean;
  /** The site has a working connection that can list the tasks. */
  canRead: boolean;
  /** How often the rest of the site was read since the tab opened. The tasks
   * come after it, each time. */
  reads: number;
  hidden: boolean;
  /** Something else on the page leads here. */
  heading?: RefObject<HTMLHeadingElement | null>;
}

/** What WordPress has planned for this site, and a way to run what is late. */
export function ScheduledTasks(props: Props) {
  const { site, name, isLive, isPaused, canRead, reads, hidden, heading } = props;
  const [status, setStatus] = useState<CronStatusOutput>();
  const [last, setLast] = useState<CronView | null>(null);
  const [asking, setAsking] = useState(false);
  const [line, setLine] = useState<string>();
  const [copied, setCopied] = useState(false);
  const running = useAction();
  const reading = useAction();
  const copying = useAction();

  useEffect(() => {
    let current = true;
    // Without it, the section only doesn't say when it last ran.
    const look = () =>
      cronLast(site).then(
        (view) => current && setLast(view),
        () => undefined,
      );
    void look();
    const listening = onCronChanged(() => void look());
    return () => {
      current = false;
      void listening.then((stop) => stop());
    };
  }, [site]);

  const [settings, setSettings] = useState<CronSettingsView>();
  const [choosing, setChoosing] = useState(false);
  useEffect(() => {
    if (choosing) return;
    let current = true;
    // Without them, the section only doesn't say how often it runs.
    cronSettings(site).then(
      (view) => current && setSettings(view),
      () => undefined,
    );
    return () => {
      current = false;
    };
  }, [site, choosing]);
  const every = settings && (settings.own ?? (isLive ? settings.shared : undefined))?.every;

  const read = () => reading.run(async () => setStatus(await cronStatus(site)));

  const readFor = useRef(0);
  const readOnce = useEffectEvent(() => {
    if (readFor.current !== reads) void read();
    readFor.current = reads;
  });
  useEffect(() => {
    if (canRead && !hidden) readOnce();
  }, [canRead, hidden, reads]);

  const runNow = () =>
    running.run(async () => {
      setAsking(false);
      setLast(await cronRun(site));
      if (canRead) {
        await new Promise((resolve) => setTimeout(resolve, READ_AGAIN_AFTER));
        await read();
      }
    });

  const showLine = () =>
    copying.run(async () => {
      setCopied(false);
      setLine(await cronServerLine(site));
    });

  const tasks = status?.overdue_tasks ?? [];
  const oldest = tasks[0];
  const names = [...new Set(tasks.map((task) => task.hook))];

  return (
    <section className="grid grid-cols-[minmax(0,1fr)] gap-2.5" aria-label="Scheduled tasks">
      <div className="toolbar">
        <h2 ref={heading} tabIndex={-1} className="heading mr-auto outline-none">
          Scheduled tasks
        </h2>
        {canRead && (
          <button className="btn" disabled={reading.busy || running.busy} onClick={() => read()}>
            <Icon name="refresh" />
            Check tasks
          </button>
        )}
        <button
          className="btn btn-primary"
          disabled={running.busy || isPaused}
          onClick={() => (isLive ? setAsking(true) : void runNow())}
        >
          <Icon name="clock" />
          Run now
        </button>
      </div>

      <p role="status" className="status">
        {running.busy || reading.busy ? (
          <>
            <Icon name="spinner" className="icon-sm spin" />
            {running.busy ? "Asking WordPress to run its tasks…" : "Reading the tasks…"}
          </>
        ) : reading.error ? (
          // Reading the site fails for the same reason, and says so loudly.
          `WPKeep couldn't read the tasks. ${reading.error}`
        ) : status ? (
          oldest ? (
            `${count(status.overdue, "task")} overdue. The oldest has waited ${duration(oldest.due_at, new Date().toISOString())}.`
          ) : (
            `Nothing is overdue.${status.next_at ? ` The next task is due at ${when(status.next_at)}.` : ""}`
          )
        ) : (
          !canRead &&
          "With a working connection over SSH or the agent, WPKeep can also show which tasks are overdue."
        )}
      </p>
      {names.length > 0 && (
        <p className="meta wrap-anywhere">
          {names.slice(0, MOST_SHOWN).join(", ")}
          {names.length > MOST_SHOWN && ", and others"}
        </p>
      )}
      {status?.disabled && oldest && (
        <Warning>
          Visits don't start tasks on this site, because DISABLE_WP_CRON is on. Its server needs a
          cron job, and it seems to have none that works.
        </Warning>
      )}
      {last &&
        (last.state === "failed" ? (
          <ErrorNote>
            {last.problem} <span className="block">WPKeep tried at {when(last.asked_at)}.</span>
          </ErrorNote>
        ) : (
          <p className="meta">{lastRun(last)}</p>
        ))}
      {[running.error, copying.error].map(
        (error, place) => error && <ErrorNote key={place}>{error}</ErrorNote>,
      )}

      {asking && (
        <div className="notice" role="group" aria-label="Please confirm">
          <p>
            Run the overdue tasks of {name} now? This is a live site. Late posts are published and
            waiting emails are sent, and WordPress may install its own automatic updates.
          </p>
          <div className="toolbar">
            <button className="btn btn-primary" onClick={() => void runNow()}>
              Run tasks
            </button>
            <button className="btn" autoFocus onClick={() => setAsking(false)}>
              Cancel
            </button>
          </div>
        </div>
      )}

      {choosing && (
        <CronSettings site={site} isLive={isLive} onClose={() => setChoosing(false)} />
      )}
      {settings && !choosing && (
        <p className="meta">
          {every
            ? `WPKeep runs overdue tasks ${interval(every).toLowerCase()} while it is open${isPaused ? ", but not while the site is paused" : ""}.`
            : "WPKeep doesn't run this site's tasks by itself."}
        </p>
      )}

      {line === undefined ? (
        <div className="toolbar">
          <button className="btn btn-quiet" disabled={choosing} onClick={() => setChoosing(true)}>
            Change automatic runs
          </button>
          <button className="btn btn-quiet" disabled={copying.busy} onClick={() => void showLine()}>
            Run tasks without WPKeep
          </button>
        </div>
      ) : (
        <div className="notice" role="group" aria-label="Run tasks without WPKeep">
          <p>
            Add this line to the cron jobs of the website's server, for example with{" "}
            <code>crontab -e</code> or in your hosting panel. The tasks then run every 5 minutes,
            also while WPKeep is closed.
          </p>
          <code className="wrap-anywhere select-text">{line}</code>
          <div className="toolbar">
            <button
              className="btn btn-primary"
              onClick={() =>
                copying.run(async () => {
                  await navigator.clipboard.writeText(line);
                  setCopied(true);
                })
              }
            >
              {copied ? "Copied" : "Copy"}
            </button>
            <button className="btn" onClick={() => setLine(undefined)}>
              Close
            </button>
          </div>
        </div>
      )}
    </section>
  );
}
