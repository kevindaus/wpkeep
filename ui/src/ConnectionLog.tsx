import { useEffect, useRef, useState } from "react";

import { connectionLog, errorMessage, onSitesChanged } from "./core";
import type { LogLineView } from "./generated/LogLineView";
import { ErrorNote } from "./Note";

const time = (at: string) => new Date(at).toLocaleTimeString();

/** The steps of connecting, as they happen. */
export function ConnectionLog({ profile, name }: { profile: string; name: string }) {
  const [lines, setLines] = useState<LogLineView[]>();
  const [error, setError] = useState<string>();
  const list = useRef<HTMLOListElement>(null);

  useEffect(() => {
    let current = true;
    let latest = 0;
    async function read() {
      const request = ++latest;
      try {
        const answer = await connectionLog(profile);
        if (current && request === latest) setLines(answer);
      } catch (problem) {
        if (current) setError(errorMessage(problem));
      }
    }
    void read();
    const listening = onSitesChanged(() => void read());
    return () => {
      current = false;
      void listening.then((stop) => stop());
    };
  }, [profile]);

  // The newest line is the interesting one.
  useEffect(() => {
    if (list.current) list.current.scrollTop = list.current.scrollHeight;
  }, [lines]);

  if (error) return <ErrorNote>{error}</ErrorNote>;
  if (!lines) return null;
  if (lines.length === 0) return <p className="text-ink-muted">Nothing has happened yet since WPKeep started.</p>;
  return (
    <ol className="log" role="log" aria-label={`Connection log for ${name}`} ref={list}>
      {lines.map((line, index) => (
        <li key={index} className={line.kind}>
          <time dateTime={line.at}>{time(line.at)}</time> {line.text}
        </li>
      ))}
    </ol>
  );
}
