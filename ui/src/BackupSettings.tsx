import { type FormEvent, useEffect, useState } from "react";

import {
  backupFolderChoose,
  backupFolderReset,
  backupSettings,
  backupSettingsSave,
  backupSettingsShare,
  errorMessage,
  recoveryCode,
} from "./core";
import { Field } from "./Field";
import type { BackupSchedule } from "./generated/BackupSchedule";
import type { BackupScope } from "./generated/BackupScope";
import type { BackupSettings as Settings } from "./generated/BackupSettings";
import type { BackupSettingsView } from "./generated/BackupSettingsView";
import { Icon } from "./Icon";
import { ErrorNote } from "./Note";
import { RecoveryCode } from "./RecoveryCode";
import { SheetHeader } from "./SheetHeader";
import { useAction } from "./useAction";
import { clock, days, size } from "./words";

const scopes: Record<BackupScope, string> = {
  database: "Only the database",
  content: "The database and wp-content",
  everything: "The database and the whole site folder",
};
const NIGHT = 120;

interface Props {
  /** Left out for the settings of all sites. */
  site?: string;
  onClose: () => void;
}

/** What is being typed. Lists have one entry per line. */
interface Draft {
  settings: Settings;
  isOwn: boolean;
  keep: string;
  folders: string;
  tables: string;
}

const lines = (text: string) =>
  text
    .split("\n")
    .map((line) => line.trim().replace(/^\/+|\/+$/g, ""))
    .filter(Boolean);

const draftOf = ({ settings, is_own }: BackupSettingsView): Draft => ({
  settings,
  isOwn: is_own,
  keep: String(settings.keep),
  folders: settings.leave_out.join("\n"),
  tables: settings.leave_out_tables.join("\n"),
});

/** What, when and how often, for all sites or for one. */
export function BackupSettings({ site, onClose }: Props) {
  const [saved, setSaved] = useState<BackupSettingsView>();
  const [draft, setDraft] = useState<Draft>();
  const [loadError, setLoadError] = useState<string>();
  const [asksForCode, setAsksForCode] = useState(false);
  const { busy, error, run } = useAction();

  useEffect(() => {
    let current = true;
    backupSettings(site).then(
      (view) => {
        if (!current) return;
        setSaved(view);
        setDraft(draftOf(view));
      },
      (problem) => current && setLoadError(errorMessage(problem)),
    );
    return () => {
      current = false;
    };
  }, [site]);

  const change = (part: Partial<Draft>) => setDraft((old) => old && { ...old, ...part });
  const set = (part: Partial<Settings>) =>
    draft && change({ settings: { ...draft.settings, ...part } });

  async function save() {
    if (!draft) return;
    const isShared = site !== undefined && !draft.isOwn;
    const { schedule } = draft.settings;
    let needsCode = false;
    const isDone = await run(async () => {
      if (isShared) return backupSettingsShare(site);
      if (schedule.every !== "never") {
        try {
          needsCode = !(await recoveryCode()).is_saved;
        } catch {
          needsCode = true;
        }
        if (needsCode) return;
      }
      await backupSettingsSave(site, {
        ...draft.settings,
        keep: Number(draft.keep),
        leave_out: lines(draft.folders),
        leave_out_tables: lines(draft.tables),
      });
    });
    if (needsCode) setAsksForCode(true);
    else if (isDone) onClose();
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    void save();
  }

  /** Takes effect at once. What else was typed stays. */
  const changeFolder = (action: () => Promise<unknown>) =>
    void run(async () => {
      await action();
      const view = await backupSettings(site);
      setSaved(view);
      if (site) change({ isOwn: view.is_own });
    });

  const schedule = draft?.settings.schedule;
  function every(kind: BackupSchedule["every"]) {
    const at = schedule && "at" in schedule ? schedule.at : NIGHT;
    if (kind === "never") set({ schedule: { every: kind } });
    else if (kind === "day") set({ schedule: { every: kind, at } });
    else set({ schedule: { every: kind, day: 6, at } });
  }
  const showsFields = draft && (!site || draft.isOwn);

  const fields = draft && saved && (
    <>
      {site && (
        <Field label="Settings">
          <select
            value={draft.isOwn ? "own" : "shared"}
            onChange={(event) => change({ isOwn: event.target.value === "own" })}
          >
            <option value="shared">The same as all sites</option>
            <option value="own">Only for this site</option>
          </select>
        </Field>
      )}
      {!site && <p>For every site that has no backup settings of its own.</p>}
      {showsFields && schedule && (
        <>
          <Field label="What to copy">
            <select
              value={draft.settings.scope}
              onChange={(event) => set({ scope: event.target.value as BackupScope })}
            >
              {Object.entries(scopes).map(([scope, name]) => (
                <option key={scope} value={scope}>
                  {name}
                </option>
              ))}
            </select>
          </Field>
          <Field label="When">
            <select
              value={schedule.every}
              onChange={(event) => every(event.target.value as BackupSchedule["every"])}
            >
              <option value="never">Only by hand</option>
              <option value="day">Every day</option>
              <option value="week">Every week</option>
            </select>
          </Field>
          <label className="choice">
            <input
              type="checkbox"
              className="check"
              checked={draft.settings.before_update}
              onChange={(event) => set({ before_update: event.target.checked })}
            />
            Also before WPKeep updates a plugin or theme
          </label>
          {schedule.every === "week" && (
            <Field label="Day">
              <select
                value={schedule.day}
                onChange={(event) =>
                  set({ schedule: { ...schedule, day: Number(event.target.value) } })
                }
              >
                {days.map((day, number) => (
                  <option key={day} value={number}>
                    {day}
                  </option>
                ))}
              </select>
            </Field>
          )}
          {schedule.every !== "never" && (
            <>
              <Field label="Time">
                <input
                  type="time"
                  required
                  value={clock(schedule.at)}
                  onChange={(event) => {
                    const [hours, minutes] = event.target.value.split(":").map(Number);
                    // Empty while the user is still typing.
                    if (hours === undefined || minutes === undefined) return;
                    set({ schedule: { ...schedule, at: hours * 60 + minutes } });
                  }}
                />
              </Field>
              <p className="meta">
                This works while WPKeep is open. A backup that was missed starts when you open
                WPKeep again.
              </p>
            </>
          )}
          <Field label="How many to keep for each site">
            <input
              type="number"
              min={1}
              max={1000}
              required
              value={draft.keep}
              onChange={(event) => change({ keep: event.target.value })}
            />
          </Field>
          <p className="meta">
            Older ones are deleted once a new one is complete, except those you keep forever.
          </p>
          <details className="w-full">
            <summary className="cursor-pointer font-medium">Leave out</summary>
            <div className="grid gap-3 pt-2">
              <label className="field">
                <span className="field-label">Folders inside wp-content, one on each line</span>
                <textarea
                  className="field-area"
                  rows={5}
                  spellCheck={false}
                  value={draft.folders}
                  onChange={(event) => change({ folders: event.target.value })}
                />
              </label>
              <label className="field">
                <span className="field-label">Tables of the database, one on each line</span>
                <textarea
                  className="field-area"
                  rows={2}
                  spellCheck={false}
                  value={draft.tables}
                  onChange={(event) => change({ tables: event.target.value })}
                />
              </label>
              <p className="meta">
                A * stands for any text, as in *_logs. What is left out can't be restored later.
              </p>
            </div>
          </details>
          <div className="grid gap-1.5">
            <p className="field-label">Folder for new backups</p>
            <p className="wrap-anywhere">{saved.folder}</p>
            {saved.free === null && (
              <p className="text-danger">
                This folder isn't there now. If it is on another disk, connect the disk.
              </p>
            )}
            <div className="toolbar">
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => changeFolder(() => backupFolderChoose(site))}
              >
                <Icon name="folder" />
                Change folder
              </button>
              {!saved.is_usual_folder && (
                <button
                  type="button"
                  className="btn"
                  disabled={busy}
                  onClick={() => changeFolder(() => backupFolderReset(site))}
                >
                  Use WPKeep's folder
                </button>
              )}
            </div>
            <p className="meta">Backups you have already stay where they are.</p>
          </div>
        </>
      )}
      <p className="meta">
        {site ? "This site's backups" : "All backups"} take {size(saved.used)} on this computer
        {saved.free !== null && `, and ${size(saved.free)} is free`}.
      </p>
    </>
  );
  const problems = (loadError ?? error) && <ErrorNote>{loadError ?? error}</ErrorNote>;
  const code = asksForCode && (
    <RecoveryCode
      onSaved={() => {
        setAsksForCode(false);
        void save();
      }}
      onClose={() => setAsksForCode(false)}
    />
  );
  const cancelButton = (
    <button type="button" className="btn" onClick={onClose}>
      Cancel
    </button>
  );

  // The code has a form of its own, which can't be inside this one.
  if (site) {
    return (
      <>
        {code}
        <form className="notice" aria-label="Backup settings" onSubmit={submit}>
          {fields}
          {problems}
          <div className="toolbar">
            <button className="btn btn-primary" disabled={busy || !draft}>
              Save settings
            </button>
            {cancelButton}
          </div>
        </form>
      </>
    );
  }
  return (
    <div className="sheet">
      <SheetHeader title="Backup settings" onClose={onClose} />
      <div className="sheet-body">
        {code}
        <form id="backup-settings" className="section" onSubmit={submit}>
          {fields}
        </form>
        {problems}
      </div>
      <footer className="sheet-foot">
        <button
          form="backup-settings"
          className="btn btn-primary btn-block"
          disabled={busy || !draft}
        >
          Save settings
        </button>
        {cancelButton}
      </footer>
    </div>
  );
}
