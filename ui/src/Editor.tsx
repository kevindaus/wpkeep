import { useEffect, useEffectEvent, useState } from "react";

import { canBreakSite, ChangeCheck, useChangeCheck } from "./ChangeCheck";
import {
  errorCode,
  errorMessage,
  fileRead,
  filesChange,
  oldFilesList,
} from "./core";
import type { FileSaved } from "./generated/FileSaved";
import type { FileText } from "./generated/FileText";
import type { OldFilesView } from "./generated/OldFilesView";
import type { SiteView } from "./generated/SiteView";
import { Icon } from "./Icon";
import * as lines from "./lines";
import { ErrorNote, Warning } from "./Note";
import { AskPutBack } from "./OldVersions";
import { unsaved } from "./unsaved";
import { useAction } from "./useAction";

/** The core takes no more either. */
const LARGEST = 1024 * 1024;

type Question =
  | "live"
  | "leave"
  /** Someone else changed the file. Holds the hash of their version, or
   * nothing if the file is gone. */
  | { theirs: string | null }
  | { putBack: OldFilesView };

interface Props {
  site: SiteView;
  path: string;
  canChange: boolean;
  /** The file may have changed. */
  onChanged: () => void;
  onClose: () => void;
}

/** Shows one text file as plain text, and saves it. */
export function Editor({ site, path, canChange, onChanged, onClose }: Props) {
  const [file, setFile] = useState<FileText>();
  const [text, setText] = useState("");
  /** The user agreed to see passwords. */
  const [agreed, setAgreed] = useState(false);
  const [isPrivate, setIsPrivate] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [question, setQuestion] = useState<Question>();
  const [saved, setSaved] = useState<{ words: string; old: string | null }>();
  const { busy, error, run } = useAction();
  const check = useChangeCheck(site.id);
  const isLive = site.environment === "production";

  const { shown, ending, isMixed } = lines.read(file?.text ?? "");
  const isChanged = file?.text != null && text !== shown;
  const isTooLarge = new TextEncoder().encode(lines.write(text, ending)).length > LARGEST;

  function show(now: FileText) {
    setFile(now);
    setText(lines.read(now.text ?? "").shown);
  }

  async function open(mayBePrivate: boolean) {
    setProblem(undefined);
    try {
      show(await fileRead(site.id, path, mayBePrivate));
      setAgreed(mayBePrivate);
      setIsPrivate(false);
    } catch (failure) {
      if (errorCode(failure) === "CONFIRMATION_REQUIRED") setIsPrivate(true);
      else setProblem(errorMessage(failure));
    }
  }
  const openFirst = useEffectEvent(() => void open(false));
  useEffect(() => openFirst(), []);

  // Closing the tab of the site would lose the text.
  const ask = useEffectEvent(() => setQuestion("leave"));
  useEffect(() => {
    if (!isChanged) return;
    unsaved.set(site.id, () => ask());
    return () => void unsaved.delete(site.id);
  }, [isChanged, site.id]);

  /** `opened` is the version that this text may replace. */
  async function save(opened: string | null) {
    const sent = lines.write(text, ending);
    setQuestion(undefined);
    setSaved(undefined);
    check.clear();
    const mayBreak = canBreakSite(path);
    let wasDown = false;
    const worked = await run(async () => {
      wasDown = mayBreak && (await check.wasDown());
      let result: FileSaved;
      try {
        const input = { path, text: sent, opened };
        result = (await filesChange(
          site.id,
          ["files.write", input],
          crypto.randomUUID(),
        )) as FileSaved;
      } catch (failure) {
        if (errorCode(failure) !== "FILE_CHANGED") throw failure;
        const theirs = await current();
        // The answer of an earlier try can have been lost.
        if (theirs?.text !== sent) return setQuestion({ theirs: theirs?.hash ?? null });
        result = { hash: theirs.hash, old: null };
      }
      setFile({ text: sent, hash: result.hash });
      setSaved({ words: "Saved.", old: result.old });
      if (mayBreak) void check.look(wasDown);
    });
    if (worked) onChanged();
  }

  /** What is on the site now, or nothing if the file is gone. */
  async function current(): Promise<FileText | undefined> {
    try {
      return await fileRead(site.id, path, agreed);
    } catch (failure) {
      if (errorCode(failure) === "FILESYSTEM_ERROR") return undefined;
      throw failure;
    }
  }

  async function offerOld(id: string) {
    await run(async () => {
      const old = (await oldFilesList(site.id)).find((one) => one.id === id);
      if (!old) throw new Error("This old version isn't kept any more.");
      setQuestion({ putBack: old });
    });
  }

  const isDown = check.result?.state === "down";
  const old = saved?.old;

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-2.5" role="group" aria-label={`File ${path}`}>
      <div className="toolbar">
        <h3 className="heading mr-auto min-w-0 wrap-anywhere">{path}</h3>
        {canChange && file?.text != null && (
          <button
            className="btn btn-primary"
            disabled={busy || !isChanged || isTooLarge || question !== undefined}
            onClick={() => (isLive ? setQuestion("live") : void save(file.hash))}
          >
            {busy ? "Working…" : "Save"}
          </button>
        )}
        <button
          className="btn"
          disabled={busy}
          onClick={() => (isChanged ? setQuestion("leave") : onClose())}
        >
          Close file
        </button>
      </div>

      {isPrivate && (
        <div className="notice">
          <p>This file can hold passwords or keys. They would be shown on your screen.</p>
          <button className="btn" onClick={() => void open(true)}>
            Show it anyway
          </button>
        </div>
      )}
      {problem && <ErrorNote>{problem}</ErrorNote>}
      {!file && !problem && !isPrivate && (
        <p role="status" className="status">
          <Icon name="spinner" className="icon-sm spin" />
          Opening the file…
        </p>
      )}
      {file && file.text === null && (
        <Warning>This file isn't text in UTF-8, so WPKeep can't show it. You can download it.</Warning>
      )}

      {question === "live" && file && (
        <div className="notice" role="group" aria-label="Save to a live site">
          <p>{site.name} is a live site. The change is visible at once. Save it?</p>
          <div className="toolbar">
            <button className="btn btn-primary" onClick={() => void save(file.hash)}>
              Save to the live site
            </button>
            <button className="btn" onClick={() => setQuestion(undefined)}>
              Cancel
            </button>
          </div>
        </div>
      )}
      {question === "leave" && (
        <div className="notice" role="group" aria-label="Unsaved changes">
          <p>Your changes to this file aren't saved.</p>
          <div className="toolbar">
            <button className="btn btn-danger" onClick={onClose}>
              Discard them
            </button>
            <button className="btn" onClick={() => setQuestion(undefined)}>
              Keep editing
            </button>
          </div>
        </div>
      )}
      {typeof question === "object" && "theirs" in question && (
        <div className="notice" role="group" aria-label="Changed meanwhile">
          <Warning>
            {question.theirs === null
              ? "Someone deleted this file since you opened it. Nothing was saved."
              : "Someone changed this file since you opened it. Nothing was saved."}
          </Warning>
          <div className="toolbar">
            <button className="btn" onClick={() => void save(question.theirs)}>
              {question.theirs === null ? "Save it as a new file" : "Replace it with my version"}
            </button>
            {question.theirs !== null && (
              <button
                className="btn"
                onClick={() => {
                  setQuestion(undefined);
                  void open(agreed);
                }}
              >
                Discard mine and show theirs
              </button>
            )}
            <button className="btn" onClick={() => setQuestion(undefined)}>
              Keep editing
            </button>
          </div>
          {question.theirs !== null && (
            <p className="meta">If you replace it, WPKeep keeps their version for 30 days.</p>
          )}
        </div>
      )}
      {typeof question === "object" && "putBack" in question && (
        <AskPutBack
          old={question.putBack}
          site={site}
          before={check.wasDown}
          onEnd={(wasDown) => {
            onChanged();
            if (wasDown === undefined) return;
            setQuestion(undefined);
            setSaved({ words: "The old version is back.", old: null });
            void open(agreed);
            void check.look(wasDown);
          }}
          onClose={() => setQuestion(undefined)}
        />
      )}

      {error && <ErrorNote>{error}</ErrorNote>}
      {saved && <ChangeCheck done={saved.words} result={check.result} />}
      {old && !isChanged && question === undefined && check.result?.state !== "looking" && (
        <button
          className={`btn justify-self-start ${isDown ? "btn-primary" : ""}`}
          disabled={busy}
          onClick={() => void offerOld(old)}
        >
          <Icon name="undo" />
          Put the old version back
        </button>
      )}

      {file?.text != null && (
        <>
          {isMixed && canChange && (
            <p className="meta">
              This file has different kinds of line endings. Saving makes them all the same.
            </p>
          )}
          {isTooLarge && <Warning>This is larger than 1 MB, so WPKeep can't save it.</Warning>}
          <textarea
            className="field-area file-text"
            aria-label={`Text of ${path}`}
            rows={24}
            wrap="off"
            spellCheck={false}
            autoComplete="off"
            autoCapitalize="none"
            readOnly={!canChange || busy}
            value={text}
            onChange={(event) => setText(event.target.value)}
          />
        </>
      )}
    </div>
  );
}
