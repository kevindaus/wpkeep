import { useEffect, useRef, useState } from "react";

import { type Change, plan } from "./changes";
import type { ListedSite } from "./search";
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
      <div className="notice">
        <h2 ref={heading} tabIndex={-1}>
          {verb.ask} {what}?
        </h2>
        {tasks.length > 0 ? (
          <p>
            {count(tasks.length, "site")} will change, {live === 0 ? "none" : live} of them live.
          </p>
        ) : (
          <p>None of the selected sites can change.</p>
        )}
        {all && tasks.length > 0 && (
          <p className="warning">
            Shops, forms and security plugins stop working until they are activated again.
          </p>
        )}
        {change.verb === "update" && tasks.length > 0 && (
          <p className="warning">
            WPKeep makes no backup yet, and an update can't be undone. Make sure you have a backup.
          </p>
        )}
        {change.verb === "activate" && change.target.kind === "theme" && tasks.length > 0 && (
          <p className="warning">
            The sites will look different. Menus and widgets may need to be placed again, even
            after going back.
          </p>
        )}
        <ul className="outcomes" aria-label="Sites that will change">
          {tasks.map((task) => (
            <li key={task.site}>
              <strong>{task.name}</strong>
              <small>{task.note}</small>
            </li>
          ))}
        </ul>
        {skipped.length > 0 && (
          <>
            <h3>{count(skipped.length, "site")} skipped</h3>
            <ul className="outcomes" aria-label="Skipped sites">
              {skipped.map(({ id, name, reason }) => (
                <li key={id}>
                  <strong>{name}</strong>
                  <small>{reason}</small>
                </li>
              ))}
            </ul>
          </>
        )}
        <div className="actions">
          {tasks.length > 0 && (
            <button className={all ? "danger" : undefined} onClick={() => void start(tasks)}>
              {verb.ask} on {count(tasks.length, "site")}
            </button>
          )}
          <button className="plain" onClick={onClose}>
            {tasks.length > 0 ? "Cancel" : "Close"}
          </button>
        </div>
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
    <div className="notice">
      <h2>
        {running
          ? undoing
            ? "Putting back as before"
            : `${verb.ask} ${what}`
          : `${finished} on ${count(number("done"), "site")}`}
      </h2>
      <p role="status">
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
      {broken > 0 && (
        <p role="alert">WordPress doesn't start on {count(broken, "site")}. See below.</p>
      )}
      <ul className="outcomes" aria-label="Results">
        {(running ? rows : [...rows].sort((a, b) => rank(a) - rank(b))).map((row) => (
          <li key={row.site} className={row.problem ? "failed" : row.state}>
            <strong>{row.name}</strong>
            <small>
              {states[row.state]}
              {row.message && `. ${row.message}`}
            </small>
            {row.problem && <small>{row.problem}</small>}
          </li>
        ))}
      </ul>
      <div className="actions">
        {running ? (
          number("waiting") > 0 && (
            <button className="plain" onClick={stop}>
              Stop after the current sites
            </button>
          )
        ) : (
          <>
            <button onClick={onClose}>Close</button>
            {!undoing && back.length > 0 && (
              <button className="plain" onClick={putBack}>
                Put back as before
              </button>
            )}
          </>
        )}
      </div>
    </div>
  );
}
