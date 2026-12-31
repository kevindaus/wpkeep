import { useCallback, useEffect, useEffectEvent, useRef, useState } from "react";

import {
  errorCode,
  errorMessage,
  fileDownload,
  filesForget,
  fileUpload,
  onTransferProgress,
  operationCancel,
} from "./core";
import type { ChosenFileView } from "./generated/ChosenFileView";
import type { FilesUploadInput } from "./generated/FilesUploadInput";

/** What the user can agree to when an upload stops. */
export type Way = "again" | "replace" | "without_copy";

export interface Transfer {
  id: string;
  name: string;
  /** Nothing for a download. */
  upload?: { file: string; input: FilesUploadInput };
  path: string;
  state: "waiting" | "running" | "done" | "failed";
  done: number;
  total: number | null;
  problem?: string;
  way?: Way;
}

/** The core allows this many for each site too. */
const AT_ONCE = 2;

function wayOut(error: unknown, transfer: Transfer): Way | undefined {
  if (!transfer.upload) return undefined;
  const code = errorCode(error);
  if (code === "CONFIRMATION_REQUIRED") return "without_copy";
  return code === "FILE_CHANGED" && !transfer.upload.input.replace ? "replace" : "again";
}

/** Uploads and downloads of one site, two at a time. `onUploaded` hears about
 * each file that may be new on the site. */
export function useTransfers(site: string, onUploaded: (path: string) => void) {
  const [transfers, setTransfers] = useState<Transfer[]>([]);
  const started = useRef(new Set<string>());
  const uploaded = useEffectEvent(onUploaded);

  const change = useCallback(
    (id: string, now: Partial<Transfer>) =>
      setTransfers((all) => all.map((one) => (one.id === id ? { ...one, ...now } : one))),
    [],
  );
  const drop = useCallback(
    (id: string) => setTransfers((all) => all.filter((one) => one.id !== id)),
    [],
  );

  useEffect(() => {
    const listening = onTransferProgress(({ request, done, total }) =>
      change(request, { done, total }),
    );
    return () => void listening.then((stop) => stop());
  }, [change]);

  const start = useEffectEvent(async (transfer: Transfer) => {
    const { id, path, upload } = transfer;
    change(id, { state: "running" });
    try {
      if (upload) await fileUpload(site, upload.file, upload.input, id);
      else if (!(await fileDownload(site, path, id))) return drop(id);
      change(id, { state: "done" });
    } catch (error) {
      if (errorCode(error) === "CANCELLED") {
        drop(id);
        if (upload) void filesForget([upload.file]);
      } else {
        change(id, { state: "failed", problem: errorMessage(error), way: wayOut(error, transfer) });
      }
    }
    // Also after a failure, because nobody may know what came of it.
    if (upload) uploaded(path);
  });

  useEffect(() => {
    const running = transfers.filter(({ state }) => state === "running").length;
    const next = transfers.filter(({ id, state }) => state === "waiting" && !started.current.has(id));
    for (const transfer of next.slice(0, Math.max(0, AT_ONCE - running))) {
      started.current.add(transfer.id);
      void start(transfer);
    }
  }, [transfers]);

  const add = (path: string, name: string, size: number | null, upload?: Transfer["upload"]) => {
    const id = crypto.randomUUID();
    const added: Transfer = { id, name, path, upload, state: "waiting", done: 0, total: size };
    setTransfers((all) => [...all, added]);
  };

  return {
    transfers,
    download: (path: string, name: string, size: number | null) => add(path, name, size),
    upload: ({ id, name, size }: ChosenFileView, path: string, replace: boolean) =>
      add(path, name, size, { file: id, input: { path, replace, without_copy: false } }),
    /** The user agreed to `way`. */
    retry: ({ id, path, name, total, upload, way }: Transfer) => {
      drop(id);
      if (!upload) return add(path, name, total);
      const replace = upload.input.replace || way !== "again";
      const without_copy = upload.input.without_copy || way === "without_copy";
      add(path, name, total, { file: upload.file, input: { path, replace, without_copy } });
    },
    stop: ({ id, state, upload }: Transfer) => {
      if (state === "running") return void operationCancel(id);
      if (upload && state !== "done") void filesForget([upload.file]);
      drop(id);
    },
    clear: () => setTransfers((all) => all.filter(({ state }) => state !== "done")),
  };
}
