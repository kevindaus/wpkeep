import { type ComponentProps, useEffect, useState } from "react";

import {
  operationCancel,
  pluginsList,
  profileAdd,
  sitePause,
  siteRemove,
  siteUpdate,
  systemInfo,
} from "./core";
import type { SiteView } from "./generated/SiteView";
import { ProfileRow } from "./ProfileRow";
import { SiteDetails } from "./SiteDetails";
import { SiteEditor } from "./SiteEditor";
import { SshForm } from "./SshForm";
import { useAction } from "./useAction";
import { environments, kindName, sameAddress, statuses } from "./words";

interface Props {
  site: SiteView;
  others: SiteView[];
  kinds: string[];
}

export function SiteCard({ site, others, kinds }: Props) {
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
      const { plugins } = await pluginsList(site.id, id);
      setDetails({ info, plugins });
    });
    setRequest(undefined);
  }

  if (open === "edit") {
    return (
      <li>
        <SiteEditor
          site={site}
          others={others}
          save={(details) => siteUpdate(site.id, details)}
          onClose={() => setOpen(undefined)}
        />
      </li>
    );
  }

  return (
    <li className="site" aria-label={site.name}>
      <div className="row">
        <div>
          <h2>{site.name}</h2>
          <p>
            {site.url} · {environments[site.environment]}
            {linked && ` · Related to ${linked.name}`}
          </p>
          {(site.category || site.tags.length > 0) && (
            <p>{[site.category, ...site.tags].filter(Boolean).join(", ")}</p>
          )}
          {site.found_address && !sameAddress(site.found_address, site.url) && (
            <p>WordPress says its address is {site.found_address}. Is this the right site?</p>
          )}
        </div>
        <p className={`status ${site.status}`}>{statuses[site.status]}</p>
      </div>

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
              Show versions and plugins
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
    </li>
  );
}
