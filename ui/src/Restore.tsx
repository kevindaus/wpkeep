import { type FormEvent, useState } from "react";

import { backupRestore, backupRestoreStop } from "./core";
import type { BackupView } from "./generated/BackupView";
import type { RestoreView } from "./generated/RestoreView";
import { Field } from "./Field";
import { Icon } from "./Icon";
import { ErrorNote, Warning } from "./Note";
import { useAction } from "./useAction";
import { size } from "./words";

const when = (time: string) => new Date(time).toLocaleString();

const replaced: Record<BackupView["scope"], string> = {
  database:
    "the whole database. Orders, comments and posts from after the backup disappear. The files stay as they are",
  content:
    "the database, plugins, themes and uploads. Orders, comments, posts and files from after the backup disappear. WordPress itself stays as it is",
  everything:
    "the database and every file of the site except wp-config.php. Orders, comments, posts and files from after the backup disappear",
};

interface AskProps {
  backup: BackupView;
  /** The user types this to confirm. */
  name: string;
  isLive: boolean;
  onClose: () => void;
}

/** Asks before a restore, because nothing in WPKeep changes a site more. */
export function AskRestore({ backup, name, isLive, onClose }: AskProps) {
  const [typed, setTyped] = useState("");
  const { busy, error, run } = useAction();

  async function start(event: FormEvent) {
    event.preventDefault();
    if (await run(() => backupRestore(backup.id, typed))) onClose();
  }

  return (
    <form
      className="notice"
      aria-label="Restore this backup"
      onSubmit={(event) => void start(event)}
    >
      <p>
        Restore {name} to {when(backup.started_at)}? This replaces {replaced[backup.scope]}. What
        the backup left out, such as caches, stays too.
      </p>
      <p>
        WPKeep first makes a fresh backup of the site as it is now, so you can go back. While the
        site changes, visitors see a maintenance page. If a step fails, WPKeep undoes the restore.
      </p>
      {isLive && <Warning>This is a live site. Try the restore on a staging site first.</Warning>}
      <Field label={`Type ${name} to confirm`} icon="pencil">
        <input
          value={typed}
          autoFocus
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => setTyped(event.target.value)}
        />
      </Field>
      {error && <ErrorNote>{error}</ErrorNote>}
      <div className="toolbar">
        <button className="btn btn-danger" disabled={busy || typed.trim() !== name.trim()}>
          Restore this backup
        </button>
        <button type="button" className="btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function stageText({ stage, done, total }: RestoreView): string {
  switch (stage) {
    case "checking":
      return "Step 1 of 5: checking the backup…";
    case "backing_up":
      return "Step 2 of 5: backing up the site as it is now…";
    case "sending":
      return done > 0 && total
        ? `Step 3 of 5: sent ${size(Math.min(done, total))} of ${size(total)}. The site hasn't changed yet…`
        : "Step 3 of 5: sending the backup to the server…";
    case "restoring":
      return "Step 4 of 5: replacing the site. It can't be stopped now, and it finishes even if the connection breaks…";
    default:
      return "Step 5 of 5: checking that the site starts…";
  }
}

export const isActive = ({ stage }: RestoreView) =>
  stage !== "done" && stage !== "failed" && stage !== "cancelled";

/** How far a restore is, or how it ended. */
export function RestoreProgress({ site, restore }: { site: string; restore: RestoreView }) {
  const { error, run } = useAction();
  const { stage, problem } = restore;
  const active = isActive(restore);
  const canStop = stage === "checking" || stage === "backing_up" || stage === "sending";
  return (
    <div className="notice" role="group" aria-label="Restore">
      <p className="font-medium">Restore to {when(restore.from)}</p>
      <p role="status" className="status items-start">
        {active && <Icon name="spinner" className="icon-sm spin" />}
        {active
          ? stageText(restore)
          : stage === "done"
            ? "The site is restored. The backup from just before is in the list below."
            : stage === "cancelled"
              ? "Cancelled. The site wasn't changed."
              : "The restore didn't work."}
      </p>
      {stage === "done" && problem && (
        <Warning>But something is wrong with the site: {problem}</Warning>
      )}
      {stage === "failed" && problem && <ErrorNote>{problem}</ErrorNote>}
      {error && <ErrorNote>{error}</ErrorNote>}
      {(canStop || !active) && (
        <div className="toolbar">
          <button className="btn" onClick={() => void run(() => backupRestoreStop(site))}>
            {active ? "Cancel restore" : "Close"}
          </button>
        </div>
      )}
    </div>
  );
}
