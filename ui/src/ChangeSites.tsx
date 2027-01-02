import { useEffect, useRef, useState } from "react";

import { backsUp, type Change, isBigRelease, plan, updatesWordpress } from "./changes";
import { recoveryCode } from "./core";
import { Icon, type IconName } from "./Icon";
import { ErrorNote, Warning } from "./Note";
import type { ListedSite } from "./search";
import { RecoveryCode } from "./RecoveryCode";
import { SheetHeader } from "./SheetHeader";
import { type Row, type Task, useChanges } from "./useChanges";
import type { SoftwareReader } from "./useSoftware";
import { count } from "./words";

interface Props {
  change: Change;
  /** As they were when the user chose the change. */
  sites: ListedSite[];
  read: SoftwareReader["read"];
  onClose: () => void;
  /** While it runs, nothing else may take its place. */
  onRunning: (running: boolean) => void;
}

const states: Record<Row["state"], string> = {
  waiting: "Waiting",
  backing_up: "Backing up…",
  working: "Working…",
  done: "Done",
  failed: "Nothing changed",
  unsure: "Please check",
  not_started: "Not started",
};

const icons: Record<Row["state"], [icon: IconName, color: string]> = {
  waiting: ["dots", "text-ink-muted"],
  backing_up: ["spinner", "spin text-ink-muted"],
  working: ["spinner", "spin text-ink-muted"],
  done: ["check", "text-success"],
  failed: ["alert", "text-danger"],
  unsure: ["alert", "text-danger"],
  not_started: ["dots", "text-ink-muted"],
};

/** Once everything is over, what needs a look comes first. */
const rank = ({ state, problem }: Row) =>
  problem ? 0 : state === "failed" || state === "unsure" ? 1 : 2;

const names = {
  update: { ask: "Update", done: "Updated" },
  activate: { ask: "Activate", done: "Activated" },
  deactivate: { ask: "Deactivate", done: "Deactivated" },
  backup: { ask: "Back up", done: "Backed up" },
};

/** Asks, changes the sites one by one, and says how each one ended. */
export function ChangeSites({ change, sites, read, onClose, onRunning }: Props) {
  // What the user sees is what happens, whatever is read in the meantime.
  const [plans] = useState(() => sites.map((site) => ({ site, plan: plan(site, change) })));
  const [undoing, setUndoing] = useState(false);
  const [asksForCode, setAsksForCode] = useState(false);
  const { rows, running, start, stop } = useChanges(read);
  const heading = useRef<HTMLHeadingElement>(null);

  useEffect(() => heading.current?.focus(), []);
  useEffect(() => onRunning(running), [onRunning, running]);

  const all = change.target === "all";
  const onlyBackup = change.verb === "backup";
  const verb = names[change.verb];
  const what =
    change.target === "all"
      ? "all plugins"
      : change.target === "everything"
        ? "everything"
        : change.target === "wordpress"
          ? "WordPress"
          : change.target === "site"
            ? ""
            : change.target.label;
  /** A backup is about the site, and the rest about something on it. */
  const title = (word: string) => [word, what].filter(Boolean).join(" ");
  const tasks = plans.flatMap(({ site, plan }): Task[] =>
    "goal" in plan
      ? [{ site: site.id, name: site.name, live: site.environment === "production", backsUp: backsUp(site, change), ...plan }]
      : [],
  );
  const skipped = plans.flatMap(({ site, plan }) =>
    "skip" in plan ? [{ id: site.id, name: site.name, reason: plan.skip }] : [],
  );
  const live = tasks.filter((task) => task.live).length;
  const big = tasks.filter((task) => isBigRelease(task.goal)).length;
  const unsafe = change.verb === "update" ? tasks.filter((task) => !task.backsUp).length : 0;

  /** Nobody could open the backups without a saved code. */
  async function begin() {
    if (tasks.some((task) => task.backsUp)) {
      const isSaved = await recoveryCode().then(
        (code) => code.is_saved,
        () => false,
      );
      if (!isSaved) return setAsksForCode(true);
    }
    await start(tasks);
  }

  if (rows.length === 0) {
    return (
      <div className="sheet">
        <SheetHeader title={onlyBackup ? `Back up ${count(tasks.length, "site")}?` : `${title(verb.ask)}?`} heading={heading}>
          <p className="text-ink-muted">
            {tasks.length > 0
              ? onlyBackup
                ? "Nothing changes on the sites. The backups are kept on this computer."
                : `${count(tasks.length, "site")} will change, ${live === 0 ? "none" : live} of them live.`
              : onlyBackup
                ? "None of the selected sites can be backed up."
                : "None of the selected sites can change."}
          </p>
        </SheetHeader>
        <div className="sheet-body" tabIndex={0}>
          {all && tasks.length > 0 && (
            <Warning>
              Shops, forms and security plugins stop working until they are activated again.
            </Warning>
          )}
          {asksForCode && (
            <RecoveryCode
              next={onlyBackup ? "back up now" : "start the update"}
              onSaved={() => {
                setAsksForCode(false);
                void start(tasks);
              }}
              onClose={() => setAsksForCode(false)}
            />
          )}
          {unsafe > 0 && (
            <Warning>
              Backups before updates are off for {count(unsafe, "site")}. An update can't be undone
              there, so make sure you have a recent backup.
            </Warning>
          )}
          {change.verb === "update" && unsafe < tasks.length && (
            <p>
              WPKeep backs up {unsafe > 0 ? "the other sites" : "each site"} first. If that doesn't
              work, the site isn't updated.
            </p>
          )}
          {change.target === "everything" && tasks.length > 0 && (
            <p>
              WPKeep checks each site after every update, and goes no further on a site that has a
              problem. {unsafe < tasks.length &&
                "If a plugin or theme broke it, WPKeep puts the old version back from the backup."}
            </p>
          )}
          {tasks.some(({ goal }) => updatesWordpress(goal)) && (
            <p>
              WPKeep can't go back to the old WordPress. A backup brings back the database and, if
              you copy the whole site folder, WordPress's own files.
            </p>
          )}
          {big > 0 && (
            <Warning>
              {count(big, "site")} will get a big release. Check first that the plugins and themes
              are ready for it.
            </Warning>
          )}
          {change.verb === "activate" && change.target.kind === "theme" && tasks.length > 0 && (
            <Warning>
              The sites will look different. Menus and widgets may need to be placed again, even
              after going back.
            </Warning>
          )}
          {tasks.length > 0 && (
            <ul className="section outcomes" aria-label={onlyBackup ? "Sites to back up" : "Sites that will change"}>
              {tasks.map((task) => (
                <li key={task.site}>
                  <p className="font-medium">{task.name}</p>
                  <p className="meta">{task.note}</p>
                </li>
              ))}
            </ul>
          )}
          {skipped.length > 0 && (
            <>
              <h3 className="heading pt-1">{count(skipped.length, "site")} skipped</h3>
              <ul className="section outcomes" aria-label="Skipped sites">
                {skipped.map(({ id, name, reason }) => (
                  <li key={id}>
                    <p className="font-medium">{name}</p>
                    <p className="meta">{reason}</p>
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
        <footer className="sheet-foot">
          {tasks.length > 0 && (
            <button
              className={`btn btn-block ${change.verb === "deactivate" ? "btn-danger" : "btn-primary"}`}
              disabled={asksForCode}
              onClick={() => void begin()}
            >
              {verb.ask} {!onlyBackup && "on "}
              {count(tasks.length, "site")}
            </button>
          )}
          <button className={tasks.length > 0 ? "btn" : "btn btn-block"} onClick={onClose}>
            {tasks.length > 0 ? "Cancel" : "Close"}
          </button>
        </footer>
      </div>
    );
  }

  const number = (...wanted: Row["state"][]) =>
    rows.filter(({ state }) => wanted.includes(state)).length;
  const broken = rows.filter((row) => row.problem).length;
  const back = rows.flatMap((row): Task[] => (row.back ? [{ ...row, goal: row.back }] : []));
  const finished = undoing ? "Put back as before" : title(verb.done);
  const backingUp = number("backing_up") > 0;

  function putBack() {
    setUndoing(true);
    void start(back);
  }

  return (
    <div className="sheet">
      <SheetHeader
        title={
          running
            ? undoing
              ? "Putting back as before"
              : title(verb.ask)
            : `${finished}${onlyBackup ? "" : " on"} ${count(number("done"), "site")}`
        }
      >
        <p role="status" className="text-ink-muted">
          {running
            ? `${number("done", "failed", "unsure")} of ${count(rows.length, "site")} finished.`
            : [
                number("failed") > 0 && `${count(number("failed"), "site")} failed.`,
                number("unsure") > 0 && `${count(number("unsure"), "site")} to check.`,
                number("not_started") > 0 && `${count(number("not_started"), "site")} not started.`,
                !undoing && skipped.length > 0 && `${count(skipped.length, "site")} skipped.`,
              ]
                .filter(Boolean)
                .join(" ") || "Every site finished."}
        </p>
      </SheetHeader>
      <div className="sheet-body" tabIndex={0}>
        {broken > 0 && (
          <ErrorNote>WordPress doesn't start on {count(broken, "site")}. See below.</ErrorNote>
        )}
        <ul className="section outcomes" aria-label="Results">
          {(running ? rows : [...rows].sort((a, b) => rank(a) - rank(b))).map((row) => {
            const bad = row.state === "failed" || row.state === "unsure";
            const [icon, color] = row.problem ? icons.failed : icons[row.state];
            return (
              <li key={row.site} className="flex gap-2.5">
                <Icon name={icon} className={`icon-sm mt-0.5 ${color}`} />
                <div className="min-w-0">
                  <p className="font-medium">{row.name}</p>
                  <p className={bad ? "meta text-danger" : "meta"}>
                    {states[row.state]}
                    {row.message && `. ${row.message}`}
                  </p>
                  {row.problem && <p className="meta text-danger">{row.problem}</p>}
                </div>
              </li>
            );
          })}
        </ul>
      </div>
      <footer className="sheet-foot">
        {running ? (
          <button
            className="btn btn-block"
            disabled={number("waiting") === 0 && !backingUp && change.target !== "everything"}
            onClick={stop}
          >
            {backingUp
              ? "Stop"
              : change.target === "everything"
                ? "Stop after the current updates"
                : "Stop after the current sites"}
          </button>
        ) : (
          <>
            <button className="btn btn-primary btn-block" onClick={onClose}>
              Close
            </button>
            {!undoing && back.length > 0 && (
              <button className="btn" onClick={putBack}>
                Put back as before
              </button>
            )}
          </>
        )}
      </footer>
    </div>
  );
}
