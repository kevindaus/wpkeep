import { useEffect, useState } from "react";

import { AutoUpdateSettings } from "./AutoUpdateSettings";
import {
  autoUpdatesContinue,
  autoUpdatesHistory,
  errorMessage,
  onSiteUpdatesChanged,
  siteUpdatesStop,
} from "./core";
import type { UpdateItem } from "./generated/UpdateItem";
import type { UpdateRunView } from "./generated/UpdateRunView";
import { Icon } from "./Icon";
import { ErrorNote, Warning } from "./Note";
import type { ListedSite } from "./search";
import { useAction } from "./useAction";
import { progress } from "./useChanges";
import { count, rhythm } from "./words";

const USUALLY_SHOWN = 5;
const states: Record<UpdateItem["state"], string> = {
  waiting: "Waiting",
  working: "Updating now",
  done: "Updated",
  failed: "Failed, nothing changed",
  unsure: "Needs a look",
  put_back: "Broke the site, old version put back",
  not_started: "Not started",
};
const endings: Record<string, string> = { done: "Done", failed: "Ended early", stopped: "Stopped" };
/** What WordPress does without WPKeep. */
const itself = {
  none: undefined,
  small: "WordPress also installs its own small releases on this site.",
  all: "WordPress also installs all its own releases on this site.",
};

const isActive = ({ ended_at }: UpdateRunView) => ended_at === null;

function summary({ stage, items }: UpdateRunView): string {
  if (items.length === 0) return stage === "done" ? "Nothing to update" : (endings[stage] ?? "");
  const done = items.filter(({ state }) => state === "done").length;
  return `${endings[stage] ?? "Running"}, ${done} of ${count(items.length, "update")} installed`;
}

/** What WPKeep updates on this site by itself, and how that went. */
export function AutoUpdates({ site }: { site: ListedSite }) {
  const { id, updates, software } = site;
  const [runs, setRuns] = useState<UpdateRunView[]>([]);
  const [loadError, setLoadError] = useState<string>();
  const [open, setOpen] = useState(false);
  const [showsAll, setShowsAll] = useState(false);
  const { busy, error, run } = useAction();

  useEffect(() => {
    let current = true;
    const read = () =>
      autoUpdatesHistory(id).then(
        (runs) => {
          if (!current) return;
          setRuns(runs);
          setLoadError(undefined);
        },
        (problem) => current && setLoadError(errorMessage(problem)),
      );
    void read();
    const listening = onSiteUpdatesChanged(() => void read());
    return () => {
      current = false;
      void listening.then((stop) => stop());
    };
  }, [id]);

  const active = runs.find(isActive);
  const planned = updates && rhythm(updates.schedule);
  const note = itself[software?.info?.wordpress_updates_itself ?? "none"];
  const shown = showsAll ? runs : runs.slice(0, USUALLY_SHOWN);

  return (
    <section className="grid grid-cols-[minmax(0,1fr)] gap-2.5" aria-label="Automatic updates">
      <div className="toolbar">
        <h2 className="heading mr-auto">Automatic updates</h2>
        {active && (
          <button className="btn" disabled={busy} onClick={() => run(() => siteUpdatesStop(id))}>
            Stop after this update
          </button>
        )}
        <button className="btn" onClick={() => setOpen(true)}>
          <Icon name="clock" />
          Automatic update settings
        </button>
      </div>

      {typeof updates?.stopped === "string" && (
        <>
          <Warning>
            WPKeep stopped updating this site by itself. {updates.stopped} Look at the site, then
            let it go on.
          </Warning>
          <div>
            <button
              className="btn btn-primary"
              disabled={busy}
              onClick={() => run(() => autoUpdatesContinue(id))}
            >
              I checked the site, go on
            </button>
          </div>
        </>
      )}
      <p role="status" className="status">
        {active ? (
          <>
            <Icon name="spinner" className="icon-sm spin" />
            {progress(active) ?? "Waiting for its turn"}…
          </>
        ) : typeof updates?.stopped === "string" ? (
          "Waits for you."
        ) : planned ? (
          `Updated ${planned} while WPKeep is open.`
        ) : (
          "Off for this site."
        )}
      </p>
      {note && <p className="meta">{note}</p>}
      {(error ?? loadError) && <ErrorNote>{error ?? loadError}</ErrorNote>}
      {open && <AutoUpdateSettings sites={[site]} only={site} onClose={() => setOpen(false)} />}

      {shown.length > 0 && (
        <ul className="grid grid-cols-[minmax(0,1fr)] gap-2" aria-label="Update history">
          {shown.map((run) => (
            <li key={run.id} className="section">
              <details>
                <summary className="cursor-pointer">
                  {summary(run)}
                  <span className="meta block">
                    {new Date(run.started_at).toLocaleString()},{" "}
                    {run.by === "schedule" ? "on schedule" : "started by you"}
                  </span>
                </summary>
                <ul className="grid gap-1 pt-2">
                  {run.items.map(({ kind, name, label, from, to, state, message }) => (
                    <li key={`${kind} ${name}`} className="wrap-anywhere">
                      {label} {from} to {to}: {states[state]}
                      {message && <span className="meta block">{message}</span>}
                    </li>
                  ))}
                </ul>
              </details>
              {run.problem && <p className="wrap-anywhere">{run.problem}</p>}
            </li>
          ))}
        </ul>
      )}
      {runs.length > shown.length && (
        <div>
          <button className="btn btn-quiet" onClick={() => setShowsAll(true)}>
            Show all {runs.length}
          </button>
        </div>
      )}
    </section>
  );
}
