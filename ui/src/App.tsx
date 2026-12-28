import { useCallback, useEffect, useState } from "react";

import { appInfo, errorMessage, onSitesChanged, siteAdd, siteList, vaultStatus } from "./core";
import type { AppInfo } from "./generated/AppInfo";
import type { SiteView } from "./generated/SiteView";
import type { VaultView } from "./generated/VaultView";
import { SiteCard } from "./SiteCard";
import { SiteEditor } from "./SiteEditor";
import { Updates } from "./Updates";
import { VaultGate } from "./VaultGate";

export function App() {
  const [info, setInfo] = useState<AppInfo>();
  const [vault, setVault] = useState<VaultView>();
  const [sites, setSites] = useState<SiteView[]>();
  const [adding, setAdding] = useState(false);
  const [failure, setFailure] = useState<string>();

  const fail = useCallback((error: unknown) => setFailure(errorMessage(error)), []);
  const readSites = useCallback(() => {
    siteList().then(setSites, fail);
  }, [fail]);
  const readVault = useCallback(() => {
    vaultStatus().then(setVault, fail);
  }, [fail]);

  useEffect(() => {
    appInfo().then(setInfo, fail);
    readVault();
    // Listen first, so that no change is missed between the two.
    const listening = onSitesChanged(readSites);
    listening.then(readSites, fail);
    return () => {
      listening.then((stop) => stop(), () => {});
    };
  }, [fail, readSites, readVault]);

  if (failure) {
    return (
      <main>
        <h1>WPKeep</h1>
        <p role="alert">{failure}</p>
        {info?.updates && <Updates />}
      </main>
    );
  }

  return (
    <main>
      <header className="row">
        <h1>Sites</h1>
        {!adding && <button onClick={() => setAdding(true)}>Add site</button>}
      </header>

      {vault && <VaultGate vault={vault} onChange={readVault} />}
      {adding && (
        <SiteEditor others={sites ?? []} save={siteAdd} onClose={() => setAdding(false)} />
      )}
      {info?.connection_kinds.length === 0 && (
        <p className="notice">
          This version can keep a list of sites but can't connect to them yet.
        </p>
      )}

      {sites?.length === 0 && !adding && <p>No sites yet. Add your first one.</p>}
      <ul>
        {sites?.map((site) => (
          <SiteCard
            key={site.id}
            site={site}
            others={sites.filter((other) => other.id !== site.id)}
            kinds={info?.connection_kinds ?? []}
          />
        ))}
      </ul>
      {info && <footer>WPKeep {info.version}</footer>}
      {info?.updates && <Updates />}
    </main>
  );
}
