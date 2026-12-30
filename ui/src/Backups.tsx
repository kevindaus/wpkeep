import { useEffect, useEffectEvent, useRef, useState } from "react";

import { BackupSettings } from "./BackupSettings";
import {
  backupCancel,
  backupDelete,
  backupKeep,
  backupList,
  backupRestoreState,
  backupSaveCopy,
  backupSettings,
  backupShow,
  backupStart,
  errorMessage,
  onBackupsChanged,
  operationCancel,
  recoveryCode,
} from "./core";
import type { BackupProgress } from "./generated/BackupProgress";
import type { BackupSettingsView } from "./generated/BackupSettingsView";
import type { BackupView } from "./generated/BackupView";
import type { RestoreView } from "./generated/RestoreView";
import { Icon } from "./Icon";
import { Menu } from "./Menu";
import { ErrorNote } from "./Note";
import { OpenBackup } from "./OpenBackup";
import { RecoveryCode } from "./RecoveryCode";
import { AskRestore, isActive, RestoreProgress } from "./Restore";
import { useAction } from "./useAction";
import { count, duration, rhythm, size } from "./words";

const startedBy: Record<BackupView["started_by"], string> = {
  hand: "Started by hand",
  schedule: "On schedule",
  update: "Before an update",
  restore: "Before a restore",
};

const states: Record<BackupView["state"], string> = {
  running: "Running",
  complete: "Complete and checked",
  failed: "Failed",
  cancelled: "Cancelled",
};

const scopes: Record<BackupView["scope"], string> = {
  database: "Database",
  content: "Database and wp-content",
  everything: "Database and all files",
};

const when = (time: string) => new Date(time).toLocaleString();

function progressText({ stage, done, total }: BackupProgress): string {
  if (stage === "waiting") return "Waiting for another backup on this server…";
  if (stage === "checking") return "Reading the backup again to check it…";
  if (done === 0) return "Looking at what there is to copy…";
  // The size is an estimate, so the end may come a little earlier or later.
  return total ? `Copied ${size(done)} of about ${size(total)}…` : `Copied ${size(done)}…`;
}

function contents(backup: BackupView): string {
  return [
    scopes[backup.scope],
    backup.scope !== "database" && count(backup.files, "file"),
    backup.wordpress_version && `WordPress ${backup.wordpress_version}`,
    backup.plugins !== null && count(backup.plugins, "plugin"),
    backup.links > 0 && `${count(backup.links, "link")} to other folders`,
    backup.changed_files > 0 && `${count(backup.changed_files, "file")} changed during the copy`,
  ]
    .filter(Boolean)
    .join(", ");
}

type Question = { about: "delete" | "copy" | "restore"; backup: BackupView };

interface Props {
  site: string;
  name: string;
  isLive: boolean;
  canBackUp: boolean;
  hasSsh: boolean;
  /** The site is another one now, so what is known about it is out of date. */
  onRestored: () => void;
}

/** What a site's backups are, and what the user can do with them. */
export function Backups({ site, name, isLive, canBackUp, hasSsh, onRestored }: Props) {
  const [backups, setBackups] = useState<BackupView[]>();
  const [open, setOpen] = useState<"first" | "code" | "file" | "settings">();
  const [settings, setSettings] = useState<BackupSettingsView>();
  const [question, setQuestion] = useState<Question>();
  const [restore, setRestore] = useState<RestoreView | null>(null);
  /** The copy that is being saved. */
  const [saving, setSaving] = useState<string>();
  const [loadError, setLoadError] = useState<string>();
  const { busy, error, run } = useAction();

  useEffect(() => {
    let current = true;
    const read = () =>
      Promise.all([backupList(site), backupSettings(site), backupRestoreState(site)]).then(
        ([list, settings, restore]) => {
          if (!current) return;
          setBackups(list);
          setSettings(settings);
          setRestore(restore);
          setLoadError(undefined);
        },
        (problem) => current && setLoadError(errorMessage(problem)),
      );
    void read();
    const listening = onBackupsChanged(() => void read());
    return () => {
      current = false;
      void listening.then((stop) => stop());
    };
  }, [site]);

  const restores = Boolean(restore && isActive(restore));
  // Only when it ends while the tab is open.
  const wasRestoring = useRef(false);
  const tellRestored = useEffectEvent(onRestored);
  useEffect(() => {
    if (wasRestoring.current && restore?.stage === "done") tellRestored();
    wasRestoring.current = restores;
  }, [restores, restore?.stage]);

  const running = backups?.find((backup) => backup.state === "running");
  const last = backups?.find((backup) => backup.state === "complete" && !backup.is_missing);

  const planned = settings && rhythm(settings.settings.schedule);

  const start = () =>
    run(async () => {
      let isSaved = false;
      try {
        isSaved = (await recoveryCode()).is_saved;
      } catch {
        // The panel shows what is wrong with the code, and how to repair it.
      }
      if (isSaved) await backupStart(site);
      else setOpen("first");
    });

  async function saveCopy(backup: BackupView) {
    const request = crypto.randomUUID();
    setQuestion(undefined);
    setSaving(request);
    await run(() => backupSaveCopy(backup.id, request));
    setSaving(undefined);
  }

  return (
    <section className="grid grid-cols-[minmax(0,1fr)] gap-2.5" aria-label="Backups">
      <div className="toolbar">
        <h2 className="heading mr-auto">Backups</h2>
        {running && !restores ? (
          <button className="btn" onClick={() => run(() => backupCancel(running.id))}>
            Cancel backup
          </button>
        ) : (
          <button
            className="btn btn-primary"
            disabled={!canBackUp || !hasSsh || busy || !backups || restores}
            onClick={() => void start()}
          >
            <Icon name="archive" />
            Back up now
          </button>
        )}
        <Menu label="More about backups" icon="dots">
          {(close) => (
            <>
              <button
                className="menu-item"
                onClick={() => {
                  close();
                  setOpen("settings");
                }}
              >
                <Icon name="clock" />
                Backup settings
              </button>
              <button
                className="menu-item"
                onClick={() => {
                  close();
                  setOpen("code");
                }}
              >
                <Icon name="key" />
                Recovery code
              </button>
              <button
                className="menu-item"
                onClick={() => {
                  close();
                  setOpen("file");
                }}
              >
                <Icon name="folder" />
                Open a backup file
              </button>
            </>
          )}
        </Menu>
      </div>

      <p role="status" className="status">
        {running?.progress ? (
          <>
            <Icon name="spinner" className="icon-sm spin" />
            {progressText(running.progress)}
          </>
        ) : saving ? (
          <>
            <Icon name="spinner" className="icon-sm spin" />
            Saving the copy…
            <button className="btn btn-quiet" onClick={() => operationCancel(saving)}>
              Cancel copy
            </button>
          </>
        ) : last ? (
          `Last good backup: ${when(last.started_at)}, ${size(last.size)}.`
        ) : (
          backups && "This site has no backup yet."
        )}
      </p>
      {!hasSsh && (
        <p className="meta">Backing up and restoring need an SSH connection to this site.</p>
      )}
      {planned && settings && (
        <p className="meta">
          Backed up {planned} while WPKeep is open. The newest {settings.settings.keep} stay.
        </p>
      )}
      {(error ?? loadError) && <ErrorNote>{error ?? loadError}</ErrorNote>}

      {(open === "first" || open === "code") && (
        <RecoveryCode
          next={open === "first" ? "back up now" : undefined}
          onSaved={() => {
            setOpen(undefined);
            if (open === "first") void run(() => backupStart(site));
          }}
          onClose={() => setOpen(undefined)}
        />
      )}
      {open === "settings" && <BackupSettings site={site} onClose={() => setOpen(undefined)} />}
      {open === "file" && <OpenBackup onClose={() => setOpen(undefined)} />}
      {restore && <RestoreProgress site={site} restore={restore} />}
      {question?.about === "restore" && (
        <AskRestore
          key={question.backup.id}
          backup={question.backup}
          name={name}
          isLive={isLive}
          onClose={() => setQuestion(undefined)}
        />
      )}
      {question && question.about !== "restore" && (
        <div className="notice" role="group" aria-label="Please confirm">
          {question.about === "delete" ? (
            <p>
              Delete the backup from {when(question.backup.started_at)}? The file is removed from
              this computer and can't be brought back.
              {question.backup.id === last?.id && " This is the site's last good backup."}
            </p>
          ) : (
            <p>
              Save the backup from {when(question.backup.started_at)} as a ZIP file? The copy isn't
              encrypted. It holds the site's database, with user accounts and everything else that
              is private.
            </p>
          )}
          <div className="toolbar">
            {question.about === "delete" ? (
              <button
                className="btn btn-danger"
                disabled={busy}
                onClick={async () => {
                  if (await run(() => backupDelete(question.backup.id))) setQuestion(undefined);
                }}
              >
                Delete backup
              </button>
            ) : (
              <button
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void saveCopy(question.backup)}
              >
                Choose where to save
              </button>
            )}
            <button className="btn" autoFocus onClick={() => setQuestion(undefined)}>
              Cancel
            </button>
          </div>
        </div>
      )}

      {backups && backups.length > 0 && (
        <ul className="backups">
          {backups.map((backup) => (
            <BackupRow
              key={backup.id}
              backup={backup}
              busy={busy || restores}
              canRestore={canBackUp && hasSsh && !running}
              onAsk={(about) => setQuestion({ about, backup })}
              onRun={(action) => void run(action)}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

interface RowProps {
  backup: BackupView;
  busy: boolean;
  canRestore: boolean;
  onAsk: (about: Question["about"]) => void;
  onRun: (action: () => Promise<unknown>) => void;
}

function BackupRow({ backup, busy, canRestore, onAsk, onRun }: RowProps) {
  const isWhole = backup.state === "complete" && !backup.is_missing;
  const look =
    backup.state === "failed" || backup.is_missing ? "status-bad" : isWhole ? "status-ok" : "";
  return (
    <li className="backup" aria-label={`Backup from ${when(backup.started_at)}`}>
      <div className="min-w-0 flex-1 basis-56">
        <p className="font-medium">
          {when(backup.started_at)}
          {backup.is_kept && <span className="chip ml-2 bg-primary-soft">Kept forever</span>}
        </p>
        <p className="meta wrap-anywhere">
          {startedBy[backup.started_by]}
          {backup.ended_at && `, took ${duration(backup.started_at, backup.ended_at)}`}
        </p>
        {backup.state === "complete" && <p className="meta wrap-anywhere">{contents(backup)}</p>}
        {backup.problem && <p className="wrap-anywhere text-danger">{backup.problem}</p>}
        {backup.is_missing && (
          <p className="text-danger">
            The file is gone from this computer. It may have been moved or deleted.
          </p>
        )}
      </div>
      {backup.state === "complete" && <p className="tabular-nums">{size(backup.size)}</p>}
      <p className={`status ${look}`}>
        {isWhole && <Icon name="check" className="icon-sm" />}
        {backup.is_missing ? "File missing" : states[backup.state]}
      </p>
      {backup.state !== "running" && (
        <Menu label={`Actions for the backup from ${when(backup.started_at)}`} icon="dots">
          {(close) => {
            const item = (text: string, action: () => void, disabled = false) => (
              <button
                className="menu-item"
                disabled={busy || disabled}
                onClick={() => {
                  close();
                  action();
                }}
              >
                {text}
              </button>
            );
            return (
              <>
                {isWhole && item("Restore this backup", () => onAsk("restore"), !canRestore)}
                {isWhole && item("Show in folder", () => onRun(() => backupShow(backup.id)))}
                {isWhole && item("Save as ZIP", () => onAsk("copy"))}
                {isWhole &&
                  item(backup.is_kept ? "Stop keeping forever" : "Keep forever", () =>
                    onRun(() => backupKeep(backup.id, !backup.is_kept)),
                  )}
                {backup.state === "complete"
                  ? item("Delete", () => onAsk("delete"))
                  : item("Remove from the history", () => onRun(() => backupDelete(backup.id)))}
              </>
            );
          }}
        </Menu>
      )}
    </li>
  );
}
