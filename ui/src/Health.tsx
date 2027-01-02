import { type ReactNode, useState } from "react";

import { healthCheck, healthIgnore, operationCancel } from "./core";
import type { Check } from "./generated/Check";
import type { Finding } from "./generated/Finding";
import type { FindingView } from "./generated/FindingView";
import type { HealthView } from "./generated/HealthView";
import { Icon } from "./Icon";
import { ErrorNote } from "./Note";
import { useAction } from "./useAction";
import { count, duration } from "./words";

/** What is checked, for when WPKeep can't tell. */
const checks: Record<Check, string> = {
  errors_shown: "Error messages for visitors",
  open_registration: "Who can register",
  https: "HTTPS in WordPress's addresses",
  php_support: "PHP version",
  late_tasks: "Late scheduled tasks",
  hidden_from_search: "Search engines",
  public_log: "Access to the error log",
  certificate: "Certificate",
  https_redirect: "Redirect to HTTPS",
};
const fromOutside: Check[] = ["public_log", "certificate", "https_redirect"];

interface Advice {
  title: string;
  why: string;
  todo: string;
}

/** Everything in a finding is text that the site chose. */
function explain(finding: Finding): Advice {
  switch (finding.check) {
    case "errors_shown":
      return {
        title: "Visitors can see error messages",
        why: "They can give away folders, database details and other things that help an attacker.",
        todo: "In wp-config.php, set WP_DEBUG_DISPLAY to false, or turn WP_DEBUG off.",
      };
    case "public_log":
      return {
        title: "Anyone can open the error log",
        why: "WordPress writes its errors to wp-content/debug.log, and the server gives that file to every visitor.",
        todo: "Turn WP_DEBUG_LOG off in wp-config.php and delete the file, or block it on the server.",
      };
    case "open_registration":
      return {
        title: `Anyone can register as ${finding.role}`,
        why: "A new account can change the site at once.",
        todo: "In WordPress, under Settings and General, choose Subscriber for new users, or turn registration off.",
      };
    case "https":
      return {
        title: "WordPress uses an address without HTTPS",
        why: `Passwords sent to ${finding.address} can be read on the way.`,
        todo: "Once the site has a certificate, change both addresses under Settings and General to https://.",
      };
    case "certificate": {
      const ended = Date.parse(finding.until) < Date.now();
      const date = new Date(finding.until).toLocaleDateString(undefined, { dateStyle: "long" });
      return {
        title: `The certificate ${ended ? "ended" : "ends"} on ${date}`,
        why: "After that, browsers warn visitors away. Certificates are normally renewed earlier than this.",
        todo: "Renew it in your hosting panel, or ask the host why it wasn't renewed.",
      };
    }
    case "https_redirect":
      return {
        title: "The http:// address doesn't lead to HTTPS",
        why: "Visitors who use it get the site without encryption.",
        todo: "Turn on the redirect to HTTPS in your hosting panel or on the server.",
      };
    case "php_support":
      return {
        title: `PHP ${finding.version} gets no more security fixes`,
        why:
          finding.source === "command_line"
            ? "This is the version of the server's command line. The website may use another one."
            : "Flaws that are found in it stay open.",
        todo: "Choose a newer version in your hosting panel. Make a backup first, because old plugins may not work with it.",
      };
    case "late_tasks":
      return {
        title: `${count(finding.count, "scheduled task")} ${finding.count === 1 ? "is" : "are"} late`,
        why: `The oldest has waited ${duration(finding.since, new Date().toISOString())}. Posts, emails and updates can be stuck.`,
        todo: "Run them below, under Scheduled tasks.",
      };
    case "hidden_from_search":
      return {
        title: "The site asks search engines to stay away",
        why: "It is marked as a live site, and people may not find it.",
        todo: "In WordPress, under Settings and Reading, clear the checkbox about search engines.",
      };
  }
}

function Row({ view, children }: { view: FindingView; children: ReactNode }) {
  const { title, why, todo } = explain(view.finding);
  const bad = view.level === "problem" && !view.ignored;
  return (
    <li className={`note ${bad ? "note-error" : ""} flex-wrap`}>
      <Icon name={bad ? "alert" : "check"} className={bad ? undefined : "invisible"} />
      <div className="min-w-0 flex-1 basis-56 wrap-anywhere">
        <h3 className="font-semibold">
          {title}
          {!bad && !view.ignored && <span className="badge ml-2">Advice</span>}
        </h3>
        <p>{why}</p>
        <p>{todo}</p>
      </div>
      <div className="toolbar">{children}</div>
    </li>
  );
}

/** What can read WordPress on this site. */
type Reader = "ssh" | "agent" | undefined;

/** Why there is no answer to some checks. */
function reason(check: Check, health: HealthView, reader: Reader): string {
  if (fromOutside.includes(check)) {
    if (!health.has_outside) return "the website didn't answer WPKeep";
    return check === "public_log" && !health.has_settings
      ? "WPKeep doesn't know if there is one"
      : "the website gave no clear answer";
  }
  if (health.problem) return health.problem;
  if (health.has_settings) return "the site didn't say";
  if (reader === "ssh") return "this connection can't read it";
  return reader === "agent"
    ? "the agent isn't allowed to read it. Remove the agent and add it again to allow that"
    : "it needs SSH or the agent";
}

interface Props {
  site: string;
  health: HealthView | undefined;
  isPaused: boolean;
  reader: Reader;
  /** The rest of the site is being read, and its health after that. */
  busy: boolean;
  onShowTasks: () => void;
}

/** What is wrong with the site, and what to do about it. */
export function Health({ site, health, isPaused, reader, busy, onShowTasks }: Props) {
  const checking = useAction();
  const [request, setRequest] = useState("");
  const ignoring = useAction();
  const open = health?.findings.filter((view) => !view.ignored) ?? [];
  const ignored = health?.findings.filter((view) => view.ignored) ?? [];

  const check = () => {
    const request = crypto.randomUUID();
    setRequest(request);
    return checking.run(() => healthCheck(site, request));
  };
  const ignore = ({ finding }: FindingView, ignored: boolean) =>
    void ignoring.run(() => healthIgnore(site, finding.check, ignored));
  const working = checking.busy || busy;

  return (
    <section className="grid grid-cols-[minmax(0,1fr)] gap-2.5" aria-label="Health">
      <div className="toolbar">
        <h2 className="heading mr-auto">Health</h2>
        {checking.busy ? (
          <button className="btn" onClick={() => operationCancel(request)}>
            Cancel
          </button>
        ) : (
          <button className="btn" disabled={isPaused || busy} onClick={() => void check()}>
            <Icon name="refresh" />
            Check health
          </button>
        )}
      </div>

      <p role="status" className={health && !working && open.length === 0 ? "status status-ok" : "status"}>
        {working ? (
          <>
            <Icon name="spinner" className="icon-sm spin" />
            Checking…
          </>
        ) : health ? (
          <>
            {open.length === 0 && <Icon name="check" className="icon-sm" />}
            {open.length === 0 ? "No problems found." : `${count(open.length, "finding")}.`}{" "}
            {`Checked on ${new Date(health.checked_at).toLocaleString()}.`}
          </>
        ) : (
          "WPKeep hasn't checked the health of this site yet."
        )}
      </p>
      {[checking.error, ignoring.error].map(
        (error, place) => error && <ErrorNote key={place}>{error}</ErrorNote>,
      )}

      {open.length > 0 && (
        <ul className="grid grid-cols-[minmax(0,1fr)] gap-2.5" aria-label="Findings">
          {open.map((view) => (
            <Row key={view.finding.check} view={view}>
              {view.finding.check === "late_tasks" && (
                <button className="btn" onClick={onShowTasks}>
                  Show tasks
                </button>
              )}
              <button
                className="btn"
                aria-label={`Ignore: ${explain(view.finding).title}`}
                disabled={ignoring.busy}
                onClick={() => ignore(view, true)}
              >
                Ignore
              </button>
            </Row>
          ))}
        </ul>
      )}
      {health && health.unknown.length > 0 && (
        <details>
          <summary>WPKeep can't tell {count(health.unknown.length, "thing")}</summary>
          <ul className="mt-1.5 grid gap-1 wrap-anywhere">
            {health.unknown.map((check) => (
              <li key={check}>
                <strong className="font-semibold">{checks[check]}:</strong>{" "}
                {reason(check, health, reader)}
              </li>
            ))}
          </ul>
        </details>
      )}
      {ignored.length > 0 && (
        <details>
          <summary>{count(ignored.length, "finding")} ignored</summary>
          <ul className="mt-1.5 grid grid-cols-[minmax(0,1fr)] gap-2.5">
            {ignored.map((view) => (
              <Row key={view.finding.check} view={view}>
                <button
                  className="btn"
                  aria-label={`Show again: ${explain(view.finding).title}`}
                  disabled={ignoring.busy}
                  onClick={() => ignore(view, false)}
                >
                  Show again
                </button>
              </Row>
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}
