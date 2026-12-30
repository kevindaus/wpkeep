import { type ComponentProps, useEffect, useState } from "react";

import { Badge } from "./Badge";
import {
  operationCancel,
  profileAdd,
  siteConnect,
  sitePause,
  siteRemove,
  siteUpdate,
  systemInfo,
} from "./core";
import type { SiteView } from "./generated/SiteView";
import { ProfileRow } from "./ProfileRow";
import { type Chip, chipName, type Software } from "./search";
import { SiteDetails } from "./SiteDetails";
import { SiteEditor } from "./SiteEditor";
import { SshForm } from "./SshForm";
import { useAction } from "./useAction";
import { environments, kindName, sameAddress, statuses } from "./words";

interface Props {
  site: SiteView;
  others: SiteView[];
  kinds: string[];
  /** Another tab is in front. Everything here keeps running. */
  hidden: boolean;
  onFind: (chip: Chip) => void;
  /** Why WordPress didn't start when WPKeep last read the site. */
  problem: string | undefined;
  /** Reads the plugins and themes, and keeps them for searching. */
  readSoftware: (site: string, request: string) => Promise<Software>;
}

/** Everything about one site. */
export function SitePage({ site, others, kinds, hidden, onFind, problem, readSoftware }: Props) {
  const [open, setOpen] = useState<"edit" | "remove" | "ssh">();
  const [details, setDetails] = useState<ComponentProps<typeof SiteDetails>>();
  const [request, setRequest] = useState<string>();
  const { busy, error, run } = useAction();
  const unused = kinds.filter((kind) => !site.profiles.some((profile) => profile.kind === kind));
  const linked = others.find((other) => other.id === site.linked_site);

  // After a problem, another site could answer. Old details must not stay.
  const connected = site.status === "ready" || site.status === "degraded";
  useEffect(() => {
    if (!connected) setDetails(undefined);
  }, [connected]);

  async function readDetails() {
    const id = crypto.randomUUID();
    setRequest(id);
    setDetails(undefined);
    await run(async () => {
      const info = await systemInfo(site.id, id);
      const { plugins, themes } = await readSoftware(site.id, id);
      setDetails({ info, plugins, themes });
    });
    setRequest(undefined);
  }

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
        <p role="alert">{problem} Once it is fixed, show the versions again to check.</p>
      )}
      {open === "edit" && (
        <SiteEditor
          site={site}
          others={others}
          save={(details) => siteUpdate(site.id, details)}
          onClose={() => setOpen(undefined)}
        />
      )}

      {site.profiles.length > 0 && (
        <ul>
          {site.profiles.map((profile) => (
            <ProfileRow key={profile.id} profile={profile} paused={site.paused} />
          ))}
        </ul>
      )}
      {details && <SiteDetails {...details} />}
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
          {request ? (
            <button onClick={() => operationCancel(request)}>Cancel</button>
          ) : (
            <button
              disabled={busy || site.paused || !site.profiles.some((p) => p.has_credential)}
              onClick={readDetails}
            >
              Show versions, plugins and themes
            </button>
          )}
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
