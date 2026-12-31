import { useEffect, useEffectEvent, useState } from "react";

import { canBreakSite, ChangeCheck, useChangeCheck } from "./ChangeCheck";
import { errorCode, errorMessage, filesChange, oldFilesList, operationCancel } from "./core";
import type { OldFilesView } from "./generated/OldFilesView";
import type { SiteView } from "./generated/SiteView";
import { Icon } from "./Icon";
import { ErrorNote } from "./Note";
import { count, size } from "./words";

const ROWS_AT_ONCE = 100;

const when = (at: string) => new Date(at).toLocaleString();

interface Props {
  site: SiteView;
  /** Files may have changed. */
  onChanged: () => void;
  onClose: () => void;
}

/** What WPKeep kept of the site's files, and the way back. */
export function OldVersions({ site, onChanged, onClose }: Props) {
  const [found, setFound] = useState<OldFilesView[]>();
  const [error, setError] = useState<string>();
  const [asked, setAsked] = useState<OldFilesView>();
  const [done, setDone] = useState<string>();
  const [rows, setRows] = useState(ROWS_AT_ONCE);
  const check = useChangeCheck(site.id);

  async function read() {
    try {
      setFound(await oldFilesList(site.id));
      setError(undefined);
    } catch (problem) {
      setError(errorMessage(problem));
    }
  }
  const readFirst = useEffectEvent(() => void read());
  useEffect(() => readFirst(), []);

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-2.5">
      <div className="toolbar">
        <h3 className="heading mr-auto">Old versions</h3>
        <button className="btn" onClick={onClose}>
          Back to the files
        </button>
      </div>
      <p className="meta">
        WPKeep keeps what it replaces or deletes on this computer, encrypted, for 30 days. Changes
        that were made without WPKeep aren't here.
      </p>
      {asked && (
        <AskPutBack
          key={asked.id}
          old={asked}
          site={site}
          before={check.wasDown}
          onEnd={(wasDown) => {
            onChanged();
            void read();
            if (wasDown === undefined) return;
            setAsked(undefined);
            setDone(`${asked.path} is back.`);
            // A folder can be a plugin.
            if (canBreakSite(asked.path) || asked.entries > 1) void check.look(wasDown);
          }}
          onClose={() => setAsked(undefined)}
        />
      )}
      {done && <ChangeCheck done={done} result={check.result} />}
      {error && <ErrorNote>{error}</ErrorNote>}
      {found?.length === 0 && <p className="text-ink-muted">Nothing was replaced or deleted yet.</p>}
      {found && found.length > 0 && (
        <div className="overflow-x-auto">
          <table className="table">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">What happened</th>
                <th scope="col">Size</th>
                <th scope="col">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {found.slice(0, rows).map((old) => (
                <tr key={old.id}>
                  <td className="min-w-48">
                    <span className="wrap-anywhere">{old.path}</span>
                    {old.entries > 1 && (
                      <p className="meta">Folder with {count(old.entries - 1, "item")}</p>
                    )}
                  </td>
                  <td className="whitespace-nowrap tabular-nums">
                    {old.change === "deleted" ? "Deleted" : "Replaced"} {when(old.kept_at)}
                  </td>
                  <td className="whitespace-nowrap tabular-nums">{size(old.size)}</td>
                  <td>
                    <button
                      className="btn"
                      aria-label={`Put back ${old.path} from ${when(old.kept_at)}`}
                      onClick={() => {
                        setDone(undefined);
                        check.clear();
                        setAsked(old);
                      }}
                    >
                      <Icon name="undo" />
                      Put back
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {found && found.length > rows && (
        <button className="btn justify-self-start" onClick={() => setRows(rows + ROWS_AT_ONCE)}>
          Show more ({found.length - rows} left)
        </button>
      )}
    </div>
  );
}

interface AskProps {
  old: OldFilesView;
  site: SiteView;
  before: () => Promise<boolean>;
  /** Whether the site was down before, or nothing if it didn't work. */
  onEnd: (wasDown?: boolean) => void;
  onClose: () => void;
}

export function AskPutBack({ old, site, before, onEnd, onClose }: AskProps) {
  // The place of a replaced file is taken, and the question says so.
  const [replace, setReplace] = useState(old.change === "replaced");
  const [withoutCopy, setWithoutCopy] = useState(false);
  const [request, setRequest] = useState<string>();
  const [problem, setProblem] = useState<string>();

  async function putBack() {
    const id = crypto.randomUUID();
    setRequest(id);
    setProblem(undefined);
    let wasDown: boolean | undefined;
    try {
      const input = { old: old.id, path: old.path, replace, without_copy: withoutCopy };
      wasDown = await before();
      await filesChange(site.id, ["files.put_back", input], id);
    } catch (error) {
      wasDown = undefined;
      // The next press of the button agrees to this.
      if (errorCode(error) === "FILE_CHANGED") setReplace(true);
      if (errorCode(error) === "CONFIRMATION_REQUIRED") setWithoutCopy(true);
      setProblem(errorMessage(error));
    }
    setRequest(undefined);
    onEnd(wasDown);
  }

  return (
    <div className="notice" role="group" aria-label={`Put back ${old.path}`}>
      <p className="wrap-anywhere">
        Put {old.path} back on {site.name} as it was on {when(old.kept_at)}?
      </p>
      <p className="meta">
        {replace
          ? withoutCopy
            ? "The version that is there now will be lost."
            : "WPKeep keeps the version that is there now, so you can undo this too."
          : "Nothing on the site is replaced."}
        {site.environment === "production" && " This is a live site. The change is visible at once."}
      </p>
      {problem && <ErrorNote>{problem}</ErrorNote>}
      <div className="toolbar">
        <button
          className="btn btn-primary"
          disabled={request !== undefined}
          onClick={() => void putBack()}
        >
          {request
            ? "Putting it back…"
            : withoutCopy
              ? "Put back without a copy"
              : replace && old.change === "deleted"
                ? "Replace what is there"
                : "Put back"}
        </button>
        <button
          className="btn"
          onClick={() => (request ? void operationCancel(request) : onClose())}
        >
          {request ? "Stop" : "Cancel"}
        </button>
      </div>
    </div>
  );
}
