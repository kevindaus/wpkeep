import { useState } from "react";

import { errorMessage, uptimeCheckChange, uptimeList } from "./core";
import type { UptimeView } from "./generated/UptimeView";
import { Icon } from "./Icon";
import { Warning } from "./Note";

type Result =
  | { state: "looking" }
  | { state: UptimeView["state"] | "unknown"; problem: string; wasDown: boolean };

/** Mistakes in these files can stop the whole site. */
export const canBreakSite = (path: string) =>
  /\.(php\d?|phtml|inc)$|(^|\/)(\.htaccess|\.user\.ini|php\.ini)$/i.test(path);

/** Looks at the home page before and after a change of the site's code. */
export function useChangeCheck(site: string) {
  const [result, setResult] = useState<Result>();
  return {
    result,
    clear: () => setResult(undefined),
    /** Whether the site was known to be down before the change. */
    wasDown: async () => {
      const known = await uptimeList().catch(() => []);
      return known.some((view) => view.site === site && view.state === "down");
    },
    look: async (wasDown: boolean) => {
      setResult({ state: "looking" });
      try {
        const view = await uptimeCheckChange(site);
        const problem = view?.problem ?? "";
        setResult({ state: view?.state ?? "unknown", problem, wasDown });
      } catch (error) {
        setResult({ state: "unknown", problem: errorMessage(error), wasDown });
      }
    },
  };
}

/** What the look at the home page found. `done` says what was changed. */
export function ChangeCheck({ done, result }: { done: string; result: Result | undefined }) {
  if (!result) {
    return (
      <p role="status" className="status">
        {done}
      </p>
    );
  }
  if (result.state === "looking") {
    return (
      <p role="status" className="status">
        <Icon name="spinner" className="icon-sm spin" />
        {done} Checking the home page…
      </p>
    );
  }
  if (result.state === "down") {
    return (
      <Warning>
        {done} The home page doesn't work now. {result.problem}
        {result.wasDown && " It didn't work before this change either."}
      </Warning>
    );
  }
  return (
    <p role="status" className="status">
      {done}{" "}
      {result.state === "up"
        ? "The home page still works. WPKeep doesn't check other pages."
        : `WPKeep couldn't tell whether the home page works. ${result.problem}`}
    </p>
  );
}
