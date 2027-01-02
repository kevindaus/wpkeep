import { useCallback, useEffect, useState } from "react";

import { claudeConnect, claudeSave, claudeStatus, errorMessage, onClaudeAsked } from "./core";
import type { ClaudeAskedView } from "./generated/ClaudeAskedView";
import type { ClaudeView } from "./generated/ClaudeView";
import type { SiteView } from "./generated/SiteView";
import { ErrorNote } from "./Note";
import { SheetHeader } from "./SheetHeader";
import { useAction } from "./useAction";
import { count } from "./words";

interface Props {
  sites: Pick<SiteView, "id" | "name">[];
  onClose: () => void;
}

/** What Claude asked for, for a question about `sites`. */
const questions: Record<string, (sites: string) => string> = {
  list_sites: () => "Listed the shared sites",
  find_plugins_and_themes: () => "Searched plugins and themes",
  get_site: (sites) => `Looked at ${sites}`,
  read_site_again: (sites) => `Logged in and read ${sites}`,
};

const outcomes: Record<string, string> = {
  allowed: "You allowed it, and how it ended isn't known",
  denied: "You didn't allow it",
  done: "You allowed it, and it worked",
  failed: "You allowed it, and it didn't work as planned",
};

function question({ tool, site_names, change, outcome, was_answered }: ClaudeAskedView) {
  const sites = site_names.join(", ") || "a site that isn't shared";
  if (change) {
    const answer = outcomes[outcome ?? ""] ?? "No answer from you, so nothing changed";
    return `Asked about ${sites}: ${change}. ${answer}.`;
  }
  const what = tool.startsWith("ask_to_") ? `Wanted to change ${sites}` : questions[tool]?.(sites);
  return (what ?? tool) + (was_answered ? "" : " (not answered)");
}

/** Connects the Claude app, and says which sites it may see. */
export function ClaudeAccess({ sites, onClose }: Props) {
  const [view, setView] = useState<ClaudeView>();
  const [loadError, setLoadError] = useState<string>();
  const [wasOpened, setWasOpened] = useState(false);
  const { busy, error, run } = useAction();

  const read = useCallback(
    () =>
      claudeStatus().then(setView, (problem: unknown) => setLoadError(errorMessage(problem))),
    [],
  );
  useEffect(() => {
    const listening = onClaudeAsked(() => void read());
    listening.then(read, read);
    return () => {
      listening.then((stop) => stop(), () => {});
    };
  }, [read]);

  const shared = sites.filter((site) => view?.sites.includes(site.id));

  const save = (isOn: boolean, chosen: string[]) =>
    run(async () => {
      await claudeSave(isOn, chosen);
      await read();
    });
  const ids = (some: typeof sites) => some.map((site) => site.id);

  /** The app is opened first, so that nothing is shared when that fails. */
  const connect = () =>
    void run(async () => {
      await claudeConnect();
      setWasOpened(true);
      await claudeSave(true, ids(shared));
      await read();
    });

  function toggle(id: string) {
    const chosen = ids(shared);
    void save(
      view?.is_on ?? false,
      chosen.includes(id) ? chosen.filter((other) => other !== id) : [...chosen, id],
    );
  }

  return (
    <div className="sheet">
      <SheetHeader title="Claude" onClose={onClose}>
        {view && (
          <p className="meta" role="status">
            {view.is_on ? `On. Claude can see ${count(shared.length, "site")}.` : "Off"}
          </p>
        )}
      </SheetHeader>
      <div className="sheet-body">
        {loadError && <ErrorNote>{loadError}</ErrorNote>}
        {view && (
          <>
            <div className="section">
              <p>
                Ask the Claude app on this computer about your sites, such as which ones have an
                old plugin. It only works while WPKeep is open.
              </p>
              <p className="text-ink-muted">
                Claude sees names, addresses, tags, versions, plugins, themes, backup times and
                whether a site is up. That goes to Anthropic, like the rest of your conversation.
                It never sees logins, servers or files. Claude can ask for updates, backups and
                switched plugins or themes. Nothing happens until you click Allow here.
              </p>
              {!view.can_connect && (
                <p>The Claude app takes extensions on macOS and Windows only.</p>
              )}
            </div>
            {wasOpened && view.is_on && (
              <p className="section" role="status">
                Claude now asks whether to install the WPKeep extension. Choose Install there. Then
                ask Claude to list your WPKeep sites.
              </p>
            )}
            <fieldset className="section">
              <legend className="contents">
                <span className="heading">Sites that Claude can see</span>
              </legend>
              {sites.length === 0 && <p className="text-ink-muted">Add a site first.</p>}
              {sites.length > 1 && (
                <div className="toolbar">
                  <button
                    className="btn"
                    disabled={busy || shared.length === sites.length}
                    onClick={() => void save(view.is_on, ids(sites))}
                  >
                    Choose all
                  </button>
                  <button
                    className="btn"
                    disabled={busy || shared.length === 0}
                    onClick={() => void save(view.is_on, [])}
                  >
                    Choose none
                  </button>
                </div>
              )}
              <div>
                {sites.map((site) => (
                  <label className="choice" key={site.id}>
                    <input
                      type="checkbox"
                      className="check"
                      checked={shared.includes(site)}
                      disabled={busy}
                      onChange={() => toggle(site.id)}
                    />
                    <span className="wrap-anywhere">{site.name}</span>
                  </label>
                ))}
              </div>
              <p className="meta">Sites that you add later aren't included.</p>
            </fieldset>
            <section className="section" aria-label="What Claude asked for">
              <h3 className="heading">What Claude asked for</h3>
              {view.asked.length === 0 ? (
                <p className="text-ink-muted">Nothing yet.</p>
              ) : (
                <ol className="log">
                  {view.asked.map((asked, index) => (
                    <li key={index}>
                      <time dateTime={asked.at}>{new Date(asked.at).toLocaleString()}</time>{" "}
                      {question(asked)}
                    </li>
                  ))}
                </ol>
              )}
            </section>
          </>
        )}
        {error && <ErrorNote>{error}</ErrorNote>}
      </div>
      {view && (
        <footer className="sheet-foot">
          {view.is_on ? (
            <>
              <button
                className="btn btn-primary btn-block"
                disabled={busy}
                onClick={() => void save(false, ids(shared))}
              >
                Switch off
              </button>
              {view.can_connect && (
                <button
                  className="btn"
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await claudeConnect();
                      setWasOpened(true);
                    })
                  }
                >
                  Install again
                </button>
              )}
            </>
          ) : (
            view.can_connect && (
              <button
                className="btn btn-primary btn-block"
                disabled={busy || shared.length === 0}
                onClick={connect}
              >
                Connect to Claude
              </button>
            )
          )}
        </footer>
      )}
    </div>
  );
}
