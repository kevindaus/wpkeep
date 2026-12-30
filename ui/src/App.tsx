import { useCallback, useEffect, useMemo, useState } from "react";

import { appInfo, errorMessage, onSitesChanged, siteConnect, siteList, vaultStatus } from "./core";
import type { AppInfo } from "./generated/AppInfo";
import type { SiteView } from "./generated/SiteView";
import type { VaultView } from "./generated/VaultView";
import { everything, onlyChip } from "./search";
import { SiteBrowser } from "./SiteBrowser";
import { SitePage } from "./SitePage";
import { TabBar } from "./TabBar";
import { Updates } from "./Updates";
import { useAction } from "./useAction";
import { useSoftware } from "./useSoftware";
import { useTabs } from "./useTabs";
import { VaultGate } from "./VaultGate";

export function App() {
  const [info, setInfo] = useState<AppInfo>();
  const [vault, setVault] = useState<VaultView>();
  const [sites, setSites] = useState<SiteView[]>();
  const [search, setSearch] = useState(everything);
  const tabs = useTabs();
  const software = useSoftware();
  const { error, run } = useAction();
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

  const listed = useMemo(
    () => sites?.map((site) => ({ ...site, software: software.sites.get(site.id) })),
    [sites, software.sites],
  );

  if (failure) {
    return (
      <main className="failure">
        <h1>WPKeep</h1>
        <p role="alert">{failure}</p>
        {info?.updates && <Updates />}
      </main>
    );
  }

  // A tab can wait for a site that was just added, or outlive a removed one.
  const opened = tabs.open.flatMap((id) => sites?.find((site) => site.id === id) ?? []);
  const active = opened.find((site) => site.id === tabs.active)?.id;

  function open(id: string) {
    tabs.show(id);
    const status = sites?.find((site) => site.id === id)?.status;
    if (status === "registered" || status === "offline") void run(() => siteConnect(id));
  }

  return (
    <div className="app">
      <TabBar sites={opened} active={active} onOpen={tabs.show} onClose={tabs.close} />
      {vault && <VaultGate vault={vault} onChange={readVault} />}
      {error && <p role="alert">{error}</p>}

      {listed && (
        <SiteBrowser
          sites={listed}
          software={software}
          search={search}
          onSearch={setSearch}
          onOpen={open}
          onAdded={tabs.show}
          hidden={active !== undefined}
        >
          {info && <p>WPKeep {info.version}</p>}
          {info?.updates && <Updates />}
        </SiteBrowser>
      )}
      {opened.map((site) => (
        <SitePage
          key={site.id}
          site={site}
          others={sites?.filter((other) => other.id !== site.id) ?? []}
          kinds={info?.connection_kinds ?? []}
          hidden={site.id !== active}
          problem={software.sites.get(site.id)?.problem ?? undefined}
          readSoftware={software.read}
          onFind={(chip) => {
            setSearch(onlyChip(chip));
            tabs.show();
          }}
        />
      ))}
    </div>
  );
}
