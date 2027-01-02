import { useCallback, useEffect, useState } from "react";

import { claudeDecide, claudeStatus, onClaudeAsked } from "./core";
import type { ClaudeRequestView } from "./generated/ClaudeRequestView";
import { ErrorNote } from "./Note";
import { useAction } from "./useAction";

/** A question can appear right under the mouse. */
const WAIT_BEFORE_ALLOW = 1000;

/** Changes that Claude asks for. Only a click here starts one. */
export function ClaudeRequests() {
  const [requests, setRequests] = useState<ClaudeRequestView[]>([]);
  const [closed, setClosed] = useState<string[]>([]);

  const read = useCallback(
    () =>
      claudeStatus().then(
        (view) => setRequests(view?.requests ?? []),
        // The core then takes no click either.
        () => setRequests([]),
      ),
    [],
  );
  useEffect(() => {
    const listening = onClaudeAsked(() => void read());
    listening.then(read, read);
    return () => {
      listening.then((stop) => stop(), () => {});
    };
  }, [read]);

  const next = Math.min(
    ...requests
      .filter((request) => request.state === "waiting")
      .map((request) => Date.parse(request.expires_at)),
  );
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    const timer = setTimeout(() => void read(), Math.max(1000, next - Date.now() + 500));
    return () => clearTimeout(timer);
  }, [next, read]);

  const shown = requests.filter(
    ({ id, state }) => state !== "denied" && state !== "expired" && !closed.includes(id),
  );
  if (shown.length === 0) return null;
  return (
    <section aria-label="Requests from Claude" className="grid max-h-[50dvh] shrink-0 gap-3 overflow-y-auto p-4">
      {shown.map((request) => (
        <Request
          key={request.id}
          request={request}
          onDecided={read}
          onClose={() => setClosed((old) => [...old, request.id])}
        />
      ))}
    </section>
  );
}

interface Props {
  request: ClaudeRequestView;
  onDecided: () => Promise<unknown>;
  onClose: () => void;
}

function Request({ request, onDecided, onClose }: Props) {
  const { id, site_name, is_live, title, details, state, problem } = request;
  const [isReady, setIsReady] = useState(false);
  const { busy, error, run } = useAction();

  useEffect(() => {
    const timer = setTimeout(() => setIsReady(true), WAIT_BEFORE_ALLOW);
    return () => clearTimeout(timer);
  }, []);

  const decide = (isAllowed: boolean) =>
    void run(async () => {
      try {
        await claudeDecide(id, isAllowed);
      } finally {
        await onDecided();
      }
    });

  return (
    <div className="notice" role="group" aria-label={`${title} on ${site_name}`}>
      <h2 className="heading wrap-anywhere" role={state === "waiting" ? "alert" : "status"}>
        {state === "waiting" && `Claude asks: ${title} on ${site_name}?`}
        {state === "working" && `${title} on ${site_name}: working on it`}
        {state === "done" && `${title} on ${site_name}: done`}
        {state === "failed" && `${title} on ${site_name}: didn't go as planned`}
      </h2>
      {details.length > 0 && (
        <ul className="grid max-h-40 w-full gap-1 overflow-y-auto wrap-anywhere">
          {details.map((detail) => (
            <li key={detail}>{detail}</li>
          ))}
        </ul>
      )}
      {state === "waiting" && (
        <>
          <p className="text-ink-muted">
            {is_live ? "Visitors use this site. " : ""}
            Allow it only if you asked Claude for this.
          </p>
          <div className="toolbar">
            <button
              className="btn btn-primary"
              disabled={busy || !isReady}
              onClick={() => decide(true)}
            >
              Allow
            </button>
            <button className="btn" disabled={busy} onClick={() => decide(false)}>
              Don't allow
            </button>
          </div>
        </>
      )}
      {problem && <p>{problem}</p>}
      {(state === "done" || state === "failed") && (
        <button className="btn" onClick={onClose}>
          Close
        </button>
      )}
      {error && <ErrorNote>{error}</ErrorNote>}
    </div>
  );
}
