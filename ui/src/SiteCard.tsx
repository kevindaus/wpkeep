import { useState } from "react";

import {
  operationCancel,
  profileAdd,
  sitePause,
  siteRemove,
  siteUpdate,
  systemInfo,
} from "./core";
import type { SiteView } from "./generated/SiteView";
import type { SystemInfoOutput } from "./generated/SystemInfoOutput";
import { ProfileRow } from "./ProfileRow";
import { SiteEditor } from "./SiteEditor";
import { useAction } from "./useAction";
import { environments, kindName, statuses } from "./words";

interface Props {
  site: SiteView;
  others: SiteView[];
  kinds: string[];
}

export function SiteCard({ site, others, kinds }: Props) {
  const [open, setOpen] = useState<"edit" | "remove">();
  const [info, setInfo] = useState<SystemInfoOutput>();
  const [request, setRequest] = useState<string>();
  const { busy, error, run } = useAction();
  const unused = kinds.filter((kind) => !site.profiles.some((profile) => profile.kind === kind));
  const linked = others.find((other) => other.id === site.linked_site);

  async function readVersions() {
    const id = crypto.randomUUID();
    setRequest(id);
    setInfo(undefined);
    await run(async () => setInfo(await systemInfo(site.id, id)));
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
      {info && (
        <p>
          WordPress {info.wordpress_version}, PHP {info.php_version}
          {info.php_source === "command_line" && " (command line)"}
          {info.multisite && ", multisite"}
        </p>
      )}
      {error && <p role="alert">{error}</p>}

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
              disabled={busy || site.paused || site.profiles.length === 0}
              onClick={readVersions}
            >
              Show versions
            </button>
          )}
          {unused.map((kind) => (
            <button
              key={kind}
              className="plain"
              disabled={busy}
              onClick={() => run(() => profileAdd(site.id, kind, {}))}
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
