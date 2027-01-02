import { useEffect, useEffectEvent, useRef, useState } from "react";

import { AgentForm } from "./AgentSetup";
import { AutoUpdates } from "./AutoUpdates";
import { Backups } from "./Backups";
import {
  healthCheck,
  operationCancel,
  profileAdd,
  siteConnect,
  sitePause,
  siteRemove,
  siteUpdate,
  uptimeCheck,
} from "./core";
import type { AgentRemovedView } from "./generated/AgentRemovedView";
import type { SiteView } from "./generated/SiteView";
import { Files } from "./Files";
import { Health } from "./Health";
import { Icon } from "./Icon";
import { ErrorNote, Warning } from "./Note";
import { ProfileRow } from "./ProfileRow";
import { type Chip, chipName, type ListedSite, type Login } from "./search";
import { ScheduledTasks } from "./ScheduledTasks";
import { SftpSetup } from "./SftpSetup";
import { SiteDetails } from "./SiteDetails";
import { SiteEditor } from "./SiteEditor";
import { StatusLine } from "./SiteSummary";
import { SshForm } from "./SshForm";
import { Tile } from "./Tile";
import { Uptime } from "./Uptime";
import { useAction } from "./useAction";
import {
  canReadSoftware,
  canUpload,
  environments,
  hasSsh,
  kindName,
  needsAttention,
  sameAddress,
} from "./words";

interface Props {
  site: ListedSite;
  others: SiteView[];
  kinds: string[];
  /** Another tab is in front. Everything here keeps running. */
  hidden: boolean;
  onFind: (chip: Chip) => void;
  /** Where the server of this new site is. */
  login: Login | undefined;
  /** Reads the versions, plugins, themes and health, and keeps them. */
  readSoftware: (site: string, request: string) => Promise<void>;
}

/** Everything about one site. */
export function SitePage(props: Props) {
  const { site, others, kinds, hidden, onFind, login, readSoftware } = props;
  const { software, uptime } = site;
  const [open, setOpen] = useState<"edit" | "remove" | "ssh" | "sftp" | "agent" | undefined>(
    login && "ssh",
  );
  const [removedAgent, setRemovedAgent] = useState<AgentRemovedView>();
  const [request, setRequest] = useState<string>();
  const [reads, setReads] = useState(0);
  const { busy, error, run } = useAction();
  const reading = useAction();
  const checking = useAction();
  const connection = useRef<HTMLHeadingElement>(null);
  const tasks = useRef<HTMLHeadingElement>(null);
  const unused = kinds.filter((kind) => !site.profiles.some((profile) => profile.kind === kind));
  const linked = others.find((other) => other.id === site.linked_site);

  const hasAgent = site.profiles.some((profile) => profile.kind === "agent");

  const problem = software?.problem;
  const connected = (site.status === "ready" || site.status === "degraded") && !site.paused;
  const canRead = connected && canReadSoftware(site);

  async function readDetails() {
    const id = crypto.randomUUID();
    setRequest(id);
    // SFTP shows nothing of WordPress, but visitors see the website.
    const read = canRead ? readSoftware : healthCheck;
    await reading.run(() => read(site.id, id));
    setRequest(undefined);
    setReads((reads) => reads + 1);
  }

  // Once for each time the site connects, and only for a tab that was looked
  // at. What was read before stays in view until then.
  // A new connection can read more than the last one.
  const isRead = useRef<"health" | "all">(undefined);
  const readOnce = useEffectEvent(() => {
    const now = canRead ? "all" : "health";
    if (isRead.current !== now) void readDetails();
    isRead.current = now;
  });
  useEffect(() => {
    if (!connected) isRead.current = undefined;
    else if (!hidden) readOnce();
  }, [connected, canRead, hidden]);

  const waits =
    site.status === "registered" && site.profiles.some((p) => p.enabled && p.has_credential);
  const chips: Chip[] = [
    { kind: "category", value: site.category ?? "" },
    ...site.tags.map((value) => ({ kind: "tag" as const, value })),
  ];

  return (
    <main className="min-h-0 flex-1 overflow-y-auto" aria-label={site.name} hidden={hidden}>
      <header className="flex flex-wrap items-center gap-3 bg-surface px-4 py-3 md:px-7.5">
        <Tile environment={site.environment} />
        <div className="min-w-0 flex-1 basis-56">
          <h1 className="truncate text-title font-semibold">{site.name}</h1>
          <p className="meta wrap-anywhere">
            {site.url}, {environments[site.environment]}
            {linked && `, related to ${linked.name}`}
          </p>
        </div>
        <StatusLine site={site} />
        {/* The reason is below the lists, which can be long. */}
        {needsAttention(site.status) && software && (
          <button
            className="btn"
            onClick={() => {
              connection.current?.scrollIntoView();
              connection.current?.focus();
            }}
          >
            Show why
          </button>
        )}
        {waits && (
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => run(() => siteConnect(site.id))}
          >
            Connect
          </button>
        )}
        {request && canRead ? (
          <button className="btn" onClick={() => operationCancel(request)}>
            Cancel
          </button>
        ) : (
          <button className="btn" disabled={!canRead} onClick={() => void readDetails()}>
            <Icon name="refresh" />
            Read again
          </button>
        )}
      </header>

      <div className="mx-auto grid max-w-7xl grid-cols-[minmax(0,1fr)] gap-5 px-4 py-5 md:px-7.5">
        <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
          <div className="chips">
            {chips.map((chip) => (
              <button
                key={`${chip.kind}:${chip.value}`}
                className="chip"
                aria-label={`Find ${chipName(chip)}`}
                onClick={() => onFind(chip)}
              >
                <Icon name={chip.kind === "tag" ? "tag" : "folder"} className="size-3" />
                {chip.value || "No group"}
              </button>
            ))}
          </div>
          <p role="status" className="status">
            {request && <Icon name="spinner" className="icon-sm spin" />}
            {software
              ? `WPKeep read this on ${new Date(software.read_at).toLocaleString()}.`
              : !(request && canRead) &&
                (site.status === "ready" && !canReadSoftware(site)
                  ? "SFTP shows files only. Add SSH or the agent to see versions, plugins and themes."
                  : "WPKeep hasn't read this site yet. It does so once the site is connected.")}
            {request &&
              canRead &&
              (software ? " Reading again…" : "Reading versions, plugins and themes…")}
          </p>
          {site.status === "ready" && !canReadSoftware(site) && open !== "agent" && !hasAgent && (
            <button
              className="btn"
              onClick={() => {
                setOpen("agent");
                // The form is there, and focus scrolls to it.
                connection.current?.focus();
              }}
            >
              Add the agent
            </button>
          )}
        </div>
        {!site.paused && (
          <section aria-label="Website" className="flex flex-wrap items-center gap-x-4 gap-y-2">
            {uptime ? (
              <Uptime uptime={uptime} />
            ) : (
              <p className="status">WPKeep hasn't checked yet if the website is up.</p>
            )}
            <button
              className="btn"
              disabled={checking.busy}
              onClick={() => checking.run(() => uptimeCheck(site.id))}
            >
              {checking.busy ? "Checking…" : "Check website"}
            </button>
            {checking.error && <ErrorNote>{checking.error}</ErrorNote>}
          </section>
        )}
        {site.found_address && !sameAddress(site.found_address, site.url) && (
          <Warning>
            WordPress says its address is {site.found_address}. Is this the right site?
          </Warning>
        )}
        {problem && (
          <ErrorNote>{problem} Once it is fixed, read the site again to check.</ErrorNote>
        )}
        {open === "edit" && (
          <div className="inline-sheet">
            <SiteEditor
              site={site}
              others={others}
              save={(details) => siteUpdate(site.id, details)}
              onClose={() => setOpen(undefined)}
            />
          </div>
        )}
        {reading.error && <ErrorNote>{reading.error}</ErrorNote>}
        <Health
          site={site.id}
          health={site.health}
          isPaused={site.paused}
          reader={hasSsh(site) ? "ssh" : canReadSoftware(site) ? "agent" : undefined}
          busy={request !== undefined}
          onShowTasks={() => {
            tasks.current?.scrollIntoView();
            tasks.current?.focus();
          }}
        />
        {software ? (
          <SiteDetails software={software} />
        ) : (
          request && (
            // The shape of what will come.
            <div className="grid gap-3 md:grid-cols-3" aria-hidden="true">
              {["WordPress", "Plugins", "Themes"].map((part) => (
                <div key={part} className="stat">
                  <div className="skeleton h-5 w-24" />
                  <div className="skeleton h-7 w-20" />
                  <div className="skeleton h-5 w-32" />
                </div>
              ))}
            </div>
          )
        )}

        <Files site={site} hidden={hidden} />

        <Backups
          site={site.id}
          name={site.name}
          isLive={site.environment === "production"}
          canBackUp={canRead}
          hasSsh={hasSsh(site)}
          onRestored={() => void readDetails()}
        />

        <AutoUpdates site={site} />

        <ScheduledTasks
          site={site.id}
          name={site.name}
          isLive={site.environment === "production"}
          isPaused={site.paused}
          canRead={canRead}
          reads={reads}
          hidden={hidden}
          heading={tasks}
        />

        <section className="grid grid-cols-[minmax(0,1fr)] gap-2.5">
          <h2 ref={connection} tabIndex={-1} className="heading outline-none">
            Connection
          </h2>
          {site.profiles.length > 0 && (
            <ul className="grid grid-cols-[minmax(0,1fr)] gap-2.5">
              {site.profiles.map((profile) => (
                <ProfileRow
                  key={profile.id}
                  profile={profile}
                  site={site}
                  onNewAgent={() => setOpen("agent")}
                  onAgentRemoved={setRemovedAgent}
                />
              ))}
            </ul>
          )}
          {error && <ErrorNote>{error}</ErrorNote>}

          {removedAgent && (
            <div className="notice" role="status">
              <p>
                {removedAgent.is_gone
                  ? "The agent is gone from the site."
                  : `WPKeep deleted its key, so nobody can use the agent, but its files may still be on the site. Delete the folder ${removedAgent.folder} next to wp-load.php.`}
              </p>
              {removedAgent.may_be_left && (
                <p>
                  A folder named {removedAgent.may_be_left} may still be next to the website's
                  folder, where WPKeep doesn't look over SFTP. Nobody can use what is in it, and you
                  can delete it.
                </p>
              )}
              <button className="btn" onClick={() => setRemovedAgent(undefined)}>
                Close
              </button>
            </div>
          )}

          {open === "agent" && (
            <AgentForm
              site={site}
              canUpload={canUpload(site)}
              onClose={() => setOpen(undefined)}
            />
          )}
          {open === "ssh" && (
            <SshForm
              kind="ssh"
              login={login}
              save={(settings) => profileAdd(site.id, "ssh", settings)}
              onClose={() => setOpen(undefined)}
            />
          )}
          {open === "sftp" && <SftpSetup site={site} onClose={() => setOpen(undefined)} />}
          {open === "remove" ? (
            <div className="notice">
              <p>
                Remove {site.name} from WPKeep? Its saved credentials are deleted. The website
                itself doesn't change. Backup files stay on this computer, but WPKeep no longer
                lists them.
              </p>
              {hasAgent && (
                <p>
                  The WPKeep agent stays on the website, where nobody can use it. To delete it too,
                  remove it under Connection first.
                </p>
              )}
              <div className="toolbar">
                <button
                  className="btn btn-danger"
                  disabled={busy}
                  onClick={() => run(() => siteRemove(site.id))}
                >
                  Remove {site.name}
                </button>
                <button className="btn" onClick={() => setOpen(undefined)}>
                  Keep it
                </button>
              </div>
            </div>
          ) : (
            <div className="toolbar">
              {unused.map((kind) => (
                <button
                  key={kind}
                  className="btn"
                  disabled={busy}
                  onClick={() =>
                    kind === "ssh" || kind === "sftp" || kind === "agent"
                      ? setOpen(kind)
                      : run(() => profileAdd(site.id, kind, {}))
                  }
                >
                  <Icon name="plus" />
                  Add {kindName(kind)}
                </button>
              ))}
              <button className="btn" disabled={busy} onClick={() => setOpen("edit")}>
                Change
              </button>
              <button
                className="btn"
                disabled={busy}
                onClick={() => run(() => sitePause(site.id, !site.paused))}
              >
                {site.paused ? "Resume" : "Pause"}
              </button>
              <button className="btn" disabled={busy} onClick={() => setOpen("remove")}>
                Remove site
              </button>
            </div>
          )}
        </section>
      </div>
    </main>
  );
}
