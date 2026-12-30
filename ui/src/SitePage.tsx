import { useEffect, useEffectEvent, useRef, useState } from "react";

import { Badge } from "./Badge";
import {
  operationCancel,
  profileAdd,
  siteConnect,
  sitePause,
  siteRemove,
  siteUpdate,
} from "./core";
import type { SiteView } from "./generated/SiteView";
import { ProfileRow } from "./ProfileRow";
import { type Chip, chipName, type Software } from "./search";
import { SiteDetails } from "./SiteDetails";
import { SiteEditor } from "./SiteEditor";
import { SshForm } from "./SshForm";
import { useAction } from "./useAction";
import { environments, kindName, needsAttention, sameAddress, statuses } from "./words";

interface Props {
  site: SiteView;
  others: SiteView[];
  kinds: string[];
  /** Another tab is in front. Everything here keeps running. */
  hidden: boolean;
  onFind: (chip: Chip) => void;
  /** What WPKeep last read from the site, perhaps before it was last closed. */
  software: Software | undefined;
  /** Reads the versions, plugins and themes, and keeps them. */
  readSoftware: (site: string, request: string) => Promise<Software>;
}

/** Everything about one site. */
export function SitePage({ site, others, kinds, hidden, onFind, software, readSoftware }: Props) {
  const [open, setOpen] = useState<"edit" | "remove" | "ssh">();
  const [request, setRequest] = useState<string>();
  const { busy, error, run } = useAction();
  const reading = useAction();
  const connection = useRef<HTMLHeadingElement>(null);
  const unused = kinds.filter((kind) => !site.profiles.some((profile) => profile.kind === kind));
  const linked = others.find((other) => other.id === site.linked_site);

  const problem = software?.problem;
  const canRead =
    (site.status === "ready" || site.status === "degraded") &&
    !site.paused &&
    site.profiles.some((profile) => profile.has_credential);

  async function readDetails() {
    const id = crypto.randomUUID();
    setRequest(id);
    await reading.run(() => readSoftware(site.id, id));
    setRequest(undefined);
  }

  // Once for each time the site connects, and only for a tab that was looked
  // at. What was read before stays in view until then.
  const isRead = useRef(false);
  const readOnce = useEffectEvent(() => {
    if (!isRead.current) void readDetails();
    isRead.current = true;
  });
  useEffect(() => {
    if (!canRead) isRead.current = false;
    else if (!hidden) readOnce();
  }, [canRead, hidden]);

  const waits =
    site.status === "registered" && site.profiles.some((p) => p.enabled && p.has_credential);
  const chips: Chip[] = [
    { kind: "category", value: site.category ?? "" },
    ...site.tags.map((value) => ({ kind: "tag" as const, value })),
  ];

  return (
    <main className="site" aria-label={site.name} hidden={hidden}>
      <div className="row">
        <div className="title">
          <Badge name={site.name} category={site.category} />
          <div>
            <h1>{site.name}</h1>
            <p>
              {site.url} · {environments[site.environment]}
              {linked && ` · Related to ${linked.name}`}
            </p>
          </div>
        </div>
        <div className="actions">
          <p className={`status ${site.status}`}>{statuses[site.status]}</p>
          {/* The reason is below the lists, which can be long. */}
          {needsAttention(site.status) && software && (
            <button
              className="plain"
              onClick={() => {
                connection.current?.scrollIntoView();
                connection.current?.focus();
              }}
            >
              Show why
            </button>
          )}
          {waits && (
            <button disabled={busy} onClick={() => run(() => siteConnect(site.id))}>
              Connect
            </button>
          )}
        </div>
      </div>
      <div className="chips">
        {chips.map((chip) => (
          <button
            key={`${chip.kind}:${chip.value}`}
            className="chip"
            aria-label={`Find ${chipName(chip)}`}
            onClick={() => onFind(chip)}
          >
            {chip.value || "No category"}
          </button>
        ))}
      </div>
      {site.found_address && !sameAddress(site.found_address, site.url) && (
        <p>WordPress says its address is {site.found_address}. Is this the right site?</p>
      )}
      {problem && (
        <p role="alert">{problem} Once it is fixed, read the site again to check.</p>
      )}
      {open === "edit" && (
        <SiteEditor
          site={site}
          others={others}
          save={(details) => siteUpdate(site.id, details)}
          onClose={() => setOpen(undefined)}
        />
      )}

      <div className="reading">
        <p role="status">
          {software
            ? `WPKeep read this on ${new Date(software.read_at).toLocaleString()}.`
            : !request && "WPKeep hasn't read this site yet. It does so once the site is connected."}
          {request && (software ? " Reading again…" : "Reading versions, plugins and themes…")}
        </p>
        {request ? (
          <button className="plain" onClick={() => operationCancel(request)}>
            Cancel
          </button>
        ) : (
          <button className="plain" disabled={!canRead} onClick={() => void readDetails()}>
            Read again
          </button>
        )}
      </div>
      {reading.error && <p role="alert">{reading.error}</p>}
      {software && <SiteDetails software={software} />}

      <h2 ref={connection} tabIndex={-1}>
        Connection
      </h2>
      {site.profiles.length > 0 && (
        <ul>
          {site.profiles.map((profile) => (
            <ProfileRow key={profile.id} profile={profile} paused={site.paused} />
          ))}
        </ul>
      )}
      {error && <p role="alert">{error}</p>}

      {open === "ssh" && (
        <SshForm
          save={(settings) => profileAdd(site.id, "ssh", settings)}
          onClose={() => setOpen(undefined)}
        />
      )}
      {open === "remove" ? (
        <div className="notice">
          <p>
            Remove {site.name} from WPKeep? Its saved credentials are deleted. The website itself
            doesn't change.
          </p>
          <div className="actions">
            <button
              className="danger"
              disabled={busy}
              onClick={() => run(() => siteRemove(site.id))}
            >
              Remove {site.name}
            </button>
            <button className="plain" onClick={() => setOpen(undefined)}>
              Keep it
            </button>
          </div>
        </div>
      ) : (
        <div className="actions">
          {unused.map((kind) => (
            <button
              key={kind}
              className="plain"
              disabled={busy}
              onClick={() =>
                kind === "ssh" ? setOpen("ssh") : run(() => profileAdd(site.id, kind, {}))
              }
            >
              Add {kindName(kind)}
            </button>
          ))}
          <button className="plain" disabled={busy} onClick={() => setOpen("edit")}>
            Change
          </button>
          <button
            className="plain"
            disabled={busy}
            onClick={() => run(() => sitePause(site.id, !site.paused))}
          >
            {site.paused ? "Resume" : "Pause"}
          </button>
          <button className="plain" disabled={busy} onClick={() => setOpen("remove")}>
            Remove site
          </button>
        </div>
      )}
    </main>
  );
}
