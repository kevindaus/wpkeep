import { useEffect, useRef, useState } from "react";

import { type Change, plan } from "./changes";
import { Icon, type IconName } from "./Icon";
import { ErrorNote, Warning } from "./Note";
import type { ListedSite } from "./search";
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
  working: "Working…",
  done: "Done",
  failed: "Nothing changed",
  unsure: "Please check",
  not_started: "Not started",
};

const icons: Record<Row["state"], [icon: IconName, color: string]> = {
  waiting: ["dots", "text-ink-muted"],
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
};

/** Asks, changes the sites one by one, and says how each one ended. */
export function ChangeSites({ change, sites, read, onClose, onRunning }: Props) {
  // What the user sees is what happens, whatever is read in the meantime.
  const [plans] = useState(() => sites.map((site) => ({ site, plan: plan(site, change) })));
  const [undoing, setUndoing] = useState(false);
  const { rows, running, start, stop } = useChanges(read);
  const heading = useRef<HTMLHeadingElement>(null);

  useEffect(() => heading.current?.focus(), []);
  useEffect(() => onRunning(running), [onRunning, running]);

  const all = change.target === "all";
  const what = change.target === "all" ? "all plugins" : change.target.label;
  const verb = names[change.verb];
  const tasks = plans.flatMap(({ site, plan }): Task[] =>
    "goal" in plan
      ? [{ site: site.id, name: site.name, live: site.environment === "production", ...plan }]
      : [],
  );
  const skipped = plans.flatMap(({ site, plan }) =>
    "skip" in plan ? [{ id: site.id, name: site.name, reason: plan.skip }] : [],
  );
  const live = tasks.filter((task) => task.live).length;

  if (rows.length === 0) {
    return (
      <div className="sheet">
        <SheetHeader title={`${verb.ask} ${what}?`} heading={heading}>
          <p className="text-ink-muted">
            {tasks.length > 0
              ? `${count(tasks.length, "site")} will change, ${live === 0 ? "none" : live} of them live.`
              : "None of the selected sites can change."}
          </p>
        </SheetHeader>
        <div className="sheet-body" tabIndex={0}>
          {all && tasks.length > 0 && (
            <Warning>
              Shops, forms and security plugins stop working until they are activated again.
            </Warning>
          )}
          {change.verb === "update" && tasks.length > 0 && (
            <Warning>
              WPKeep doesn't make a backup before an update yet, and an update can't be undone. Make
              sure you have a recent one.
            </Warning>
          )}
          {change.verb === "activate" && change.target.kind === "theme" && tasks.length > 0 && (
            <Warning>
              The sites will look different. Menus and widgets may need to be placed again, even
              after going back.
            </Warning>
          )}
          {tasks.length > 0 && (
            <ul className="section outcomes" aria-label="Sites that will change">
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
              onClick={() => void start(tasks)}
            >
              {verb.ask} on {count(tasks.length, "site")}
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
  const finished = undoing ? "Put back as before" : `${verb.done} ${what}`;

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
              : `${verb.ask} ${what}`
            : `${finished} on ${count(number("done"), "site")}`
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
          <button className="btn btn-block" disabled={number("waiting") === 0} onClick={stop}>
            Stop after the current sites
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
