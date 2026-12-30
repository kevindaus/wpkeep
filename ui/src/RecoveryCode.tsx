import { type FormEvent, useEffect, useState } from "react";

import {
  errorCode,
  errorMessage,
  recoveryCode,
  recoveryCodeEnter,
  recoveryCodeReplace,
  recoveryCodeSaved,
} from "./core";
import type { RecoveryCodeView } from "./generated/RecoveryCodeView";
import { Field } from "./Field";
import { ErrorNote } from "./Note";
import { useAction } from "./useAction";

interface Props {
  /** A backup starts once the code is saved. */
  isFirst: boolean;
  onSaved: () => void;
  onClose: () => void;
}

/** Shows the code that opens the backups when this computer can't. */
export function RecoveryCode({ isFirst, onSaved, onClose }: Props) {
  const [saved, setSaved] = useState<RecoveryCodeView>();
  const [isLost, setIsLost] = useState(false);
  const [asks, setAsks] = useState(false);
  const [typed, setTyped] = useState("");
  const [copied, setCopied] = useState(false);
  const [loadError, setLoadError] = useState<string>();
  const { busy, error, run } = useAction();

  async function read() {
    try {
      setSaved(await recoveryCode());
      setIsLost(false);
    } catch (problem) {
      setIsLost(errorCode(problem) === "CREDENTIAL_UNREADABLE");
      setLoadError(errorMessage(problem));
    }
  }
  useEffect(() => void read(), []);

  async function enter(event: FormEvent) {
    event.preventDefault();
    if (!(await run(() => recoveryCodeEnter(typed)))) return;
    setLoadError(undefined);
    setTyped("");
    if (isFirst) onSaved();
    else await read();
  }

  async function replace() {
    if (!(await run(recoveryCodeReplace))) return;
    setAsks(false);
    setLoadError(undefined);
    await read();
  }

  return (
    <div className="notice" role="group" aria-label="Recovery code">
      {saved && (
        <>
          <p>
            {isFirst && !saved.is_saved && "Save this code before the first backup. "}
            Backups are encrypted, and WPKeep keeps the key in this computer's password store. If
            this computer breaks, this code is the only way to open them. Keep it in a password
            manager or on paper, not only on this computer.
          </p>
          <p className="recovery-code">{saved.code}</p>
          <div className="toolbar">
            {!saved.is_saved && (
              <button
                className="btn btn-primary"
                disabled={busy}
                onClick={async () => {
                  if (await run(recoveryCodeSaved)) onSaved();
                }}
              >
                {isFirst ? "I saved it, back up now" : "I saved it"}
              </button>
            )}
            <button
              className="btn"
              onClick={() =>
                void run(async () => {
                  await navigator.clipboard.writeText(saved.code);
                  setCopied(true);
                })
              }
            >
              {copied ? "Copied" : "Copy code"}
            </button>
            <button className="btn" onClick={onClose}>
              {saved.is_saved ? "Close" : "Not now"}
            </button>
          </div>
        </>
      )}
      {loadError && <ErrorNote>{loadError}</ErrorNote>}
      {isLost && !asks && (
        <form className="contents" onSubmit={(event) => void enter(event)}>
          <Field label="Recovery code" icon="key">
            <input
              value={typed}
              autoComplete="off"
              spellCheck={false}
              onChange={(event) => setTyped(event.target.value)}
            />
          </Field>
          <div className="toolbar">
            <button className="btn btn-primary" disabled={busy || !typed.trim()}>
              Use this code
            </button>
            <button type="button" className="btn" onClick={() => setAsks(true)}>
              I lost the code
            </button>
            <button type="button" className="btn" onClick={onClose}>
              Cancel
            </button>
          </div>
        </form>
      )}
      {asks && (
        <>
          <p>
            Make a new code? New backups will use it. The backups you have now can then only be
            opened with the old code, so without it they are lost.
          </p>
          <div className="toolbar">
            <button className="btn btn-danger" disabled={busy} onClick={() => void replace()}>
              Make a new code
            </button>
            <button className="btn" onClick={() => setAsks(false)}>
              Go back
            </button>
          </div>
        </>
      )}
      {error && <ErrorNote>{error}</ErrorNote>}
    </div>
  );
}
