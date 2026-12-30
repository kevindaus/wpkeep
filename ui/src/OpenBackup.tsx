import { type FormEvent, useState } from "react";

import { backupOpenFile, operationCancel } from "./core";
import { Field } from "./Field";
import { ErrorNote } from "./Note";
import { useAction } from "./useAction";

/** For a backup that isn't in the list, such as one from another computer. */
export function OpenBackup({ onClose }: { onClose: () => void }) {
  const [code, setCode] = useState("");
  const [request, setRequest] = useState<string>();
  const [isSaved, setIsSaved] = useState(false);
  const { busy, error, run } = useAction();

  async function open(event: FormEvent) {
    event.preventDefault();
    const id = crypto.randomUUID();
    setRequest(id);
    setIsSaved(false);
    await run(async () => setIsSaved(await backupOpenFile(code, id)));
    setRequest(undefined);
  }

  return (
    <form className="notice" aria-label="Open a backup file" onSubmit={(event) => void open(event)}>
      <p>
        Choose a WPKeep backup file, also one from another computer, and save it as a ZIP file. The
        copy isn't encrypted.
      </p>
      <Field label="Recovery code, only for a backup from another computer" icon="key">
        <input
          value={code}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => setCode(event.target.value)}
        />
      </Field>
      {error && <ErrorNote>{error}</ErrorNote>}
      <p role="status" className="empty:hidden">
        {isSaved && "The copy is saved."}
      </p>
      <div className="toolbar">
        <button className="btn btn-primary" disabled={busy}>
          Choose file
        </button>
        {request ? (
          <button type="button" className="btn" onClick={() => operationCancel(request)}>
            Cancel copy
          </button>
        ) : (
          <button type="button" className="btn" onClick={onClose}>
            Close
          </button>
        )}
      </div>
    </form>
  );
}
