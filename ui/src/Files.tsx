import { type FormEvent, useEffect, useEffectEvent, useRef, useState } from "react";

import {
  errorCode,
  errorMessage,
  type FileChange,
  filesChange,
  filesChoose,
  filesForget,
  filesList,
  onFilesAbove,
  onFilesDropped,
  operationCancel,
  sftpLikeSsh,
} from "./core";
import { Editor } from "./Editor";
import { Field } from "./Field";
import type { ChosenFileView } from "./generated/ChosenFileView";
import type { FileEntry } from "./generated/FileEntry";
import type { FilesListOutput } from "./generated/FilesListOutput";
import type { SiteView } from "./generated/SiteView";
import { Icon, type IconName } from "./Icon";
import { ErrorNote, Warning } from "./Note";
import { OldVersions } from "./OldVersions";
import { Transfers } from "./Transfers";
import { useAction } from "./useAction";
import { useTransfers } from "./useTransfers";
import { count, hasSsh, sftpOf, size } from "./words";

/** Drawing thousands of rows would hold up the window. */
const ROWS_AT_ONCE = 300;

const below = (folder: string, name: string) => (folder ? `${folder}/${name}` : name);
const folderOf = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf("/")));
const isFolder = ({ kind, link }: FileEntry) => kind === "folder" || link?.leads === "to_folder";
const isFile = ({ kind, link }: FileEntry) => kind === "file" || link?.leads === "to_file";

const rights = (bits: number | null) => bits?.toString(8).padStart(3, "0") ?? "";
const changed = (seconds: number | null) =>
  seconds === null ? "" : new Date(seconds * 1000).toLocaleString();

/** Folders first, and then by name as people sort them. */
const inOrder = (a: FileEntry, b: FileEntry) =>
  Number(isFolder(b)) - Number(isFolder(a)) ||
  a.name.localeCompare(b.name, undefined, { numeric: true });

function about({ kind, link, is_exact_name }: FileEntry): string | undefined {
  if (!is_exact_name) return "Its name isn't text, so WPKeep can't open it";
  if (kind === "other") return "Neither a file nor a folder";
  if (!link) return undefined;
  if (link.leads === "outside") return `Link out of the site's folder, to ${link.target}`;
  if (link.leads === "nowhere") return `Link to ${link.target}, which isn't there`;
  if (link.leads === "unchecked") return "Link";
  return `Link to ${link.target}`;
}

type Question =
  | { about: "folder" }
  | { about: "move"; name: string }
  | { about: "delete"; entry: FileEntry }
  | { about: "upload"; files: ChosenFileView[]; taken: string[] };

/** What is in front of the folder. */
type View = "files" | "old" | { file: string };

interface Props {
  site: SiteView;
  /** Another tab is in front. */
  hidden: boolean;
}

/** The files of a site, for sites that WPKeep reaches over SFTP. */
export function Files({ site, hidden }: Props) {
  const [isOpen, setIsOpen] = useState(false);
  const [wasShown, setWasShown] = useState(false);
  const { busy, error, run } = useAction();
  const sftp = sftpOf(site);
  const hasSftp = site.profiles.some(({ kind }) => kind === "sftp");
  if (!sftp && (hasSftp || !hasSsh(site))) return null;
  const canShow = sftp?.state === "ok" && !site.paused;
  // From then on it stays, so that a lost connection or hiding the files
  // doesn't lose sight of what is on its way.
  if (canShow && isOpen && !wasShown) setWasShown(true);

  return (
    <section className="grid grid-cols-[minmax(0,1fr)] gap-2.5" aria-label="Files">
      <div className="toolbar">
        <h2 className="heading mr-auto">Files</h2>
        {sftp && (
          <button
            className="btn"
            aria-expanded={isOpen}
            disabled={!canShow && !isOpen}
            onClick={() => setIsOpen(!isOpen)}
          >
            <Icon name="folder" />
            {isOpen ? "Hide files" : "Show files"}
          </button>
        )}
      </div>
      {!sftp && (
        <div className="notice">
          <p>
            WPKeep can show and change this site's files over SFTP. It uses the login of the SSH
            connection, and stays inside the site's own folder.
          </p>
          {error && <ErrorNote>{error}</ErrorNote>}
          <button
            className="btn"
            disabled={busy}
            onClick={async () => {
              if (await run(() => sftpLikeSsh(site.id))) setIsOpen(true);
            }}
          >
            {busy ? "Working…" : "Turn on files"}
          </button>
        </div>
      )}
      {sftp && !canShow && (
        <p className="meta">Files can be shown once the SFTP connection below works.</p>
      )}
      {sftp && wasShown && (
        <div hidden={!isOpen}>
          <Folder
            site={site}
            canChange={sftp.settings.user !== "root"}
            hidden={hidden || !isOpen}
          />
        </div>
      )}
    </section>
  );
}

/** One folder at a time, with everything that can be done in it. */
function Folder({ site, canChange, hidden }: Props & { canChange: boolean }) {
  const [path, setPath] = useState("");
  const [list, setList] = useState<FilesListOutput>();
  const [listError, setListError] = useState<string>();
  const [rows, setRows] = useState(ROWS_AT_ONCE);
  const [question, setQuestion] = useState<Question>();
  const [view, setView] = useState<View>("files");
  const [isAbove, setIsAbove] = useState(false);
  const { busy, error, run } = useAction();
  const isLive = site.environment === "production";

  // Only the last answer counts, because folders can answer out of order.
  const asked = useRef(0);
  async function read(folder: string) {
    asked.current += 1;
    const mine = asked.current;
    try {
      const found = await filesList(site.id, folder);
      if (mine !== asked.current) return;
      setList(found);
      setListError(undefined);
    } catch (problem) {
      if (mine !== asked.current) return;
      setList(undefined);
      setListError(errorMessage(problem));
    }
  }
  const readFirst = useEffectEvent(() => void read(""));
  useEffect(() => readFirst(), []);

  const transfers = useTransfers(site.id, (uploaded) => {
    if (folderOf(uploaded) === path) void read(path);
  });

  function show(folder: string) {
    setPath(folder);
    setList(undefined);
    setListError(undefined);
    setRows(ROWS_AT_ONCE);
    close();
    void read(folder);
  }

  function close() {
    if (question?.about === "upload") void filesForget(question.files.map(({ id }) => id));
    setQuestion(undefined);
  }

  function upload(files: ChosenFileView[], taken: string[]) {
    for (const file of files) {
      transfers.upload(file, below(path, file.name), taken.includes(file.name));
    }
    setQuestion(undefined);
  }

  function offer(files: ChosenFileView[]) {
    if (files.length === 0) return;
    close();
    const taken = files.filter(({ name }) => list?.entries.some((entry) => entry.name === name));
    // A live site, a file that is there or a folder: the user has to agree.
    if (isLive || taken.length > 0 || files.some((file) => !file.is_file)) {
      setQuestion({ about: "upload", files, taken: taken.map(({ name }) => name) });
    } else {
      upload(files, []);
    }
  }

  const canDrop = canChange && !hidden && view === "files" && list !== undefined;
  const dropped = useEffectEvent((files: ChosenFileView[]) => {
    if (canDrop) offer(files);
    else if (!hidden) void filesForget(files.map(({ id }) => id));
  });
  useEffect(() => {
    const listening = [onFilesDropped((files) => dropped(files)), onFilesAbove(setIsAbove)];
    return () => {
      for (const one of listening) void one.then((stop) => stop());
    };
  }, []);

  async function change(step: FileChange, request: string = crypto.randomUUID()) {
    const worked = await run(() => filesChange(site.id, step, request));
    // Also after a failure, because a part may have happened.
    void read(path);
    if (worked) setQuestion(undefined);
  }

  const entries = list ? [...list.entries].sort(inOrder) : [];
  const parts = path ? path.split("/") : [];

  if (view !== "files") {
    const shared = {
      site,
      onChanged: () => void read(path),
      onClose: () => setView("files"),
    };
    return (
      <div className="grid grid-cols-[minmax(0,1fr)] gap-2.5">
        {view === "old" ? (
          <OldVersions {...shared} />
        ) : (
          <Editor {...shared} path={view.file} canChange={canChange} />
        )}
        <Transfers all={transfers} />
      </div>
    );
  }

  return (
    <div
      className={`grid grid-cols-[minmax(0,1fr)] gap-2.5 rounded-card ${isAbove && canDrop ? "files-above" : ""}`}
    >
      <div className="toolbar">
        <nav aria-label="Folder" className="mr-auto flex min-w-0 flex-wrap items-center">
          {["Site folder", ...parts].map((name, at) => (
            <span key={at} className="inline-flex min-w-0 items-center">
              {at > 0 && <span className="text-ink-muted">/</span>}
              <button
                className="btn btn-quiet min-w-0 shrink px-2"
                aria-current={at === parts.length ? "location" : undefined}
                onClick={() => show(parts.slice(0, at).join("/"))}
              >
                <span className="truncate">{name}</span>
              </button>
            </span>
          ))}
        </nav>
        <Tool icon="refresh" label="Read this folder again" onClick={() => void read(path)} />
        {canChange && (
          <>
            <button
              className="btn"
              onClick={() => {
                close();
                setView("old");
              }}
            >
              <Icon name="undo" />
              Old versions
            </button>
            <button
              className="btn"
              disabled={!list}
              onClick={() => {
                close();
                setQuestion({ about: "folder" });
              }}
            >
              <Icon name="plus" />
              New folder
            </button>
            <button
              className="btn btn-primary"
              disabled={!list || busy}
              onClick={() => run(async () => offer(await filesChoose()))}
            >
              <Icon name="upload" />
              Upload
            </button>
          </>
        )}
      </div>
      {!canChange && (
        <p className="meta">
          This connection logs in as root, so you can look and download only. Use the site's own
          account to change files.
        </p>
      )}

      {question?.about === "folder" && (
        <NameForm
          title="New folder"
          label="Name"
          action="Make folder"
          value=""
          isLive={isLive}
          busy={busy}
          onSave={(name) => change(["files.make_folder", { path: below(path, name) }])}
          onClose={close}
        />
      )}
      {question?.about === "move" && (
        <NameForm
          key={question.name}
          title={`Rename or move ${question.name}`}
          label="Name and place, from the site's folder"
          action="Save"
          value={below(path, question.name)}
          isLive={isLive}
          busy={busy}
          onSave={(to) => change(["files.move", { from: below(path, question.name), to }])}
          onClose={close}
        />
      )}
      {question?.about === "delete" && (
        <AskDelete
          key={question.entry.name}
          entry={question.entry}
          path={below(path, question.entry.name)}
          site={site}
          onEnd={(isGone) => {
            void read(path);
            if (isGone) setQuestion(undefined);
          }}
          onClose={close}
        />
      )}
      {question?.about === "upload" && (
        <AskUpload
          files={question.files}
          taken={question.taken}
          entries={entries}
          site={site}
          onUpload={(files) => {
            void filesForget(question.files.filter((f) => !files.includes(f)).map(({ id }) => id));
            upload(files, question.taken);
          }}
          onClose={close}
        />
      )}
      {error && <ErrorNote>{error}</ErrorNote>}
      <Transfers all={transfers} />

      {listError ? (
        <ErrorNote>{listError}</ErrorNote>
      ) : !list ? (
        <p role="status" className="status">
          <Icon name="spinner" className="icon-sm spin" />
          Reading the folder…
        </p>
      ) : entries.length === 0 ? (
        <p className="text-ink-muted">This folder is empty.</p>
      ) : (
        <div className="overflow-x-auto">
          <table className="table">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Size</th>
                <th scope="col">Changed</th>
                <th scope="col" className="whitespace-nowrap">
                  Rights
                </th>
                <th scope="col">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {entries.slice(0, rows).map((entry, at) => (
                <Row
                  key={`${entry.name}/${at}`}
                  entry={entry}
                  canChange={canChange}
                  onOpen={() => {
                    const place = below(path, entry.name);
                    if (isFolder(entry)) return show(place);
                    close();
                    setView({ file: place });
                  }}
                  onDownload={() =>
                    transfers.download(below(path, entry.name), entry.name, entry.size)
                  }
                  onAsk={(next) => {
                    close();
                    setQuestion(next);
                  }}
                />
              ))}
            </tbody>
          </table>
        </div>
      )}
      {entries.length > rows && (
        <button className="btn justify-self-start" onClick={() => setRows(rows + ROWS_AT_ONCE)}>
          Show more ({count(entries.length - rows, "file")} left)
        </button>
      )}
      {list?.has_more && (
        <Warning>This folder has too many files. WPKeep shows only the first 10,000.</Warning>
      )}
    </div>
  );
}

function Tool({ icon, label, onClick }: { icon: IconName; label: string; onClick: () => void }) {
  return (
    <button className="btn btn-quiet btn-icon" aria-label={label} title={label} onClick={onClick}>
      <Icon name={icon} />
    </button>
  );
}

interface RowProps {
  entry: FileEntry;
  canChange: boolean;
  onOpen: () => void;
  onDownload: () => void;
  onAsk: (question: Question) => void;
}

/** All of the text comes from the server. */
function Row({ entry, canChange, onOpen, onDownload, onAsk }: RowProps) {
  const { name, is_exact_name } = entry;
  const note = about(entry);
  const label = (
    <>
      <Icon name={isFolder(entry) ? "folder" : "file"} className="text-ink-muted" />
      <span className="min-w-0 wrap-anywhere">{name}</span>
    </>
  );
  return (
    <tr>
      <td className="min-w-48">
        {(isFolder(entry) || isFile(entry)) && is_exact_name ? (
          <button className="file-name" onClick={onOpen}>
            {label}
          </button>
        ) : (
          <span className="file-name">{label}</span>
        )}
        {note && <p className="meta wrap-anywhere">{note}</p>}
      </td>
      <td className="whitespace-nowrap tabular-nums">
        {entry.kind === "file" && entry.size !== null && size(entry.size)}
      </td>
      <td className="whitespace-nowrap tabular-nums">{changed(entry.modified)}</td>
      <td className="whitespace-nowrap tabular-nums">{rights(entry.rights)}</td>
      <td>
        {is_exact_name && (
          <div className="flex justify-end">
            {isFile(entry) && (
              <Tool icon="download" label={`Download ${name}`} onClick={onDownload} />
            )}
            {canChange && (
              <>
                <Tool
                  icon="pencil"
                  label={`Rename or move ${name}`}
                  onClick={() => onAsk({ about: "move", name })}
                />
                <Tool
                  icon="trash"
                  label={`Delete ${name}`}
                  onClick={() => onAsk({ about: "delete", entry })}
                />
              </>
            )}
          </div>
        )}
      </td>
    </tr>
  );
}

const live = "This is a live site. The change is visible at once.";

interface NameProps {
  title: string;
  label: string;
  action: string;
  value: string;
  isLive: boolean;
  busy: boolean;
  onSave: (value: string) => void;
  onClose: () => void;
}

function NameForm({ title, label, action, value, isLive, busy, onSave, onClose }: NameProps) {
  const [text, setText] = useState(value);
  function submit(event: FormEvent) {
    event.preventDefault();
    onSave(text.replace(/^\/+|\/+$/g, ""));
  }
  return (
    <form className="notice" aria-label={title} onSubmit={submit}>
      <h3 className="heading wrap-anywhere">{title}</h3>
      <Field label={label} icon="folder">
        <input
          required
          autoFocus
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
      </Field>
      {isLive && <p className="meta">{live}</p>}
      <div className="toolbar">
        <button className="btn btn-primary" disabled={busy || text === value}>
          {busy ? "Working…" : action}
        </button>
        <button type="button" className="btn" disabled={busy} onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}

interface DeleteProps {
  entry: FileEntry;
  path: string;
  site: SiteView;
  /** Whether all of it is gone. */
  onEnd: (isGone: boolean) => void;
  onClose: () => void;
}

function AskDelete({ entry, path, site, onEnd, onClose }: DeleteProps) {
  const [request, setRequest] = useState<string>();
  const [problem, setProblem] = useState<{ text: string; needsConsent: boolean }>();
  const isLink = entry.kind === "link";

  async function remove(without_copy: boolean) {
    const id = crypto.randomUUID();
    setRequest(id);
    setProblem(undefined);
    let isGone = false;
    try {
      await filesChange(site.id, ["files.delete", { path, without_copy }], id);
      isGone = true;
    } catch (error) {
      const needsConsent = errorCode(error) === "CONFIRMATION_REQUIRED";
      setProblem({ text: errorMessage(error), needsConsent });
    }
    setRequest(undefined);
    onEnd(isGone);
  }

  return (
    <div className="notice" role="group" aria-label={`Delete ${entry.name}`}>
      <p className="wrap-anywhere">
        Delete {entry.name} from {site.name}?{" "}
        {isLink
          ? "Only the link goes. What it leads to stays."
          : entry.kind === "folder"
            ? "Everything in this folder goes too."
            : ""}
      </p>
      <p className="meta">
        WPKeep first keeps a copy on this computer, encrypted, for 30 days.
        {site.environment === "production" && ` ${live}`}
      </p>
      {problem && <ErrorNote>{problem.text}</ErrorNote>}
      <div className="toolbar">
        <button
          className="btn btn-danger"
          disabled={request !== undefined}
          onClick={() => void remove(problem?.needsConsent ?? false)}
        >
          {request ? "Deleting…" : problem?.needsConsent ? "Delete without a copy" : "Delete"}
        </button>
        <button
          className="btn"
          onClick={() => (request ? void operationCancel(request) : onClose())}
        >
          {request ? "Stop" : "Keep it"}
        </button>
      </div>
    </div>
  );
}

interface UploadProps {
  files: ChosenFileView[];
  /** Names that are there already. */
  taken: string[];
  entries: FileEntry[];
  site: SiteView;
  onUpload: (files: ChosenFileView[]) => void;
  onClose: () => void;
}

function AskUpload({ files, taken, entries, site, onUpload, onClose }: UploadProps) {
  const isTakenByFolder = (name: string) =>
    entries.some((entry) => entry.name === name && !isFile(entry));
  const possible = files.filter(({ name, is_file }) => is_file && !isTakenByFolder(name));
  const left = files.filter((file) => !possible.includes(file));
  const replaced = possible.filter(({ name }) => taken.includes(name));
  const fresh = possible.filter((file) => !replaced.includes(file));
  const names = (some: ChosenFileView[]) =>
    some.slice(0, 5).map(({ name }) => name).join(", ") +
    (some.length > 5 ? ` and ${some.length - 5} more` : "");

  return (
    <div className="notice" role="group" aria-label="Upload files">
      {possible.length > 0 && (
        <p className="wrap-anywhere">
          Upload {names(possible)} to {site.name}?
        </p>
      )}
      {replaced.length > 0 && (
        <Warning>
          {names(replaced)} {replaced.length === 1 ? "is" : "are"} there already. WPKeep keeps the
          old version on this computer for 30 days.
        </Warning>
      )}
      {left.length > 0 && (
        <Warning>
          WPKeep can't upload {names(left)}. It uploads files, not folders, and never replaces a
          folder with a file.
        </Warning>
      )}
      {site.environment === "production" && possible.length > 0 && <p className="meta">{live}</p>}
      <div className="toolbar">
        {possible.length > 0 && (
          <button className="btn btn-primary" onClick={() => onUpload(possible)}>
            {replaced.length > 0 ? "Upload and replace" : "Upload"}
          </button>
        )}
        {replaced.length > 0 && fresh.length > 0 && (
          <button className="btn" onClick={() => onUpload(fresh)}>
            Upload only the new ones
          </button>
        )}
        <button className="btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </div>
  );
}
