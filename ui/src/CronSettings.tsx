import { type FormEvent, useEffect, useState } from "react";

import { cronSettings, cronSettingsSave, errorMessage } from "./core";
import { Field } from "./Field";
import type { CronSettingsView } from "./generated/CronSettingsView";
import { ErrorNote } from "./Note";
import { SheetHeader } from "./SheetHeader";
import { useAction } from "./useAction";
import { interval } from "./words";

const choices = [5, 15, 60];
const SHARED = "shared";
const OFF = "off";

interface Props {
  /** Left out for the settings of all live sites. */
  site?: string;
  isLive?: boolean;
  onClose: () => void;
}

/** How often WPKeep has sites run their overdue tasks by itself. */
export function CronSettings({ site, isLive, onClose }: Props) {
  const [saved, setSaved] = useState<CronSettingsView>();
  const [choice, setChoice] = useState(OFF);
  const [loadError, setLoadError] = useState<string>();
  const { busy, error, run } = useAction();

  useEffect(() => {
    let current = true;
    cronSettings(site).then(
      (view) => {
        if (!current) return;
        setSaved(view);
        const used = site ? view.own : view.shared;
        setChoice(used ? String(used.every ?? OFF) : SHARED);
      },
      (problem) => current && setLoadError(errorMessage(problem)),
    );
    return () => {
      current = false;
    };
  }, [site]);

  async function submit(event: FormEvent) {
    event.preventDefault();
    const settings =
      choice === SHARED ? null : { every: choice === OFF ? null : Number(choice) };
    if (await run(() => cronSettingsSave(site, settings))) onClose();
  }

  const shared = saved?.shared.every ?? null;
  const fields = saved && (
    <>
      {!site && <p>For every live site that has no setting of its own.</p>}
      <Field label="Run overdue tasks">
        <select value={choice} onChange={(event) => setChoice(event.target.value)}>
          {site && (
            <option value={SHARED}>
              {isLive
                ? `The same as all live sites (${shared ? interval(shared).toLowerCase() : "only by hand"})`
                : "Only by hand, as this isn't a live site"}
            </option>
          )}
          {(!site || isLive || choice === OFF) && <option value={OFF}>Only by hand</option>}
          {choices.map((minutes) => (
            <option key={minutes} value={minutes}>
              {interval(minutes)}
            </option>
          ))}
        </select>
      </Field>
      <p className="meta">
        This works while WPKeep is open, and WPKeep won't ask you before each run. Late posts are
        published and waiting emails are sent, and WordPress may install its own automatic updates.
        Paused sites are left alone.
      </p>
    </>
  );
  const problems = (loadError ?? error) && <ErrorNote>{loadError ?? error}</ErrorNote>;
  const cancelButton = (
    <button type="button" className="btn" onClick={onClose}>
      Cancel
    </button>
  );

  if (site) {
    return (
      <form className="notice" aria-label="Automatic runs" onSubmit={submit}>
        {fields}
        {problems}
        <div className="toolbar">
          <button className="btn btn-primary" disabled={busy || !saved}>
            Save
          </button>
          {cancelButton}
        </div>
      </form>
    );
  }
  return (
    <div className="sheet">
      <SheetHeader title="Scheduled tasks" onClose={onClose} />
      <div className="sheet-body">
        <form id="cron-settings" className="section" onSubmit={submit}>
          {fields}
        </form>
        {problems}
      </div>
      <footer className="sheet-foot">
        <button
          form="cron-settings"
          className="btn btn-primary btn-block"
          disabled={busy || !saved}
        >
          Save
        </button>
        {cancelButton}
      </footer>
    </div>
  );
}
