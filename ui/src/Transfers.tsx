import { Icon } from "./Icon";
import type { Transfer, useTransfers, Way } from "./useTransfers";
import { size } from "./words";

const ways: Record<Way, string> = {
  again: "Try again",
  replace: "Replace it",
  without_copy: "Go on without a copy",
};

function progress({ state, done, total, upload, problem }: Transfer): string {
  if (problem) return problem;
  if (state === "waiting") return "Waiting…";
  if (state === "done") return upload ? "Uploaded" : "Downloaded";
  // The old version is kept first, and the check comes last.
  if (done === 0) return upload ? "Preparing…" : "Starting…";
  return total === null ? size(done) : `${size(done)} of ${size(total)}`;
}

/** The files that are on their way, and what became of them. */
export function Transfers({ all }: { all: ReturnType<typeof useTransfers> }) {
  const { transfers, retry, stop, clear } = all;
  if (transfers.length === 0) return null;
  return (
    <section className="section" aria-label="Transfers">
      <div className="toolbar">
        <h3 className="heading mr-auto">Transfers</h3>
        {transfers.some(({ state }) => state === "done") && (
          <button className="btn btn-quiet" onClick={clear}>
            Clear finished
          </button>
        )}
      </div>
      <ul className="grid max-h-80 grid-cols-[minmax(0,1fr)] gap-2.5 overflow-y-auto">
        {transfers.map((transfer) => {
          const { id, name, upload, state, done, total, way } = transfer;
          const isOver = state === "done" || state === "failed";
          return (
            <li key={id} className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <Icon name={upload ? "upload" : "download"} className="text-ink-muted" />
              <div className="min-w-0 flex-1 basis-48">
                <p className="font-medium wrap-anywhere">{name}</p>
                <p className={state === "failed" ? "text-danger" : "meta"} role="status">
                  {progress(transfer)}
                </p>
                {state === "running" && total !== null && total > 0 && (
                  <progress className="bar" aria-label={name} value={done} max={total} />
                )}
              </div>
              {way && (
                <button className="btn" aria-label={`${ways[way]}: ${name}`} onClick={() => retry(transfer)}>
                  {ways[way]}
                </button>
              )}
              <button
                className="btn btn-quiet"
                aria-label={`${isOver ? "Dismiss" : "Cancel"} ${name}`}
                onClick={() => stop(transfer)}
              >
                {isOver ? "Dismiss" : "Cancel"}
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
