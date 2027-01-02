import { useCallback, useEffect, useMemo, useState } from "react";

import { ClaudeRequests } from "./ClaudeRequests";
import {
  appInfo,
  autoUpdatesOverview,
  backupOverview,
  errorMessage,
  healthList,
  onAutoUpdatesChanged,
  onBackupEnded,
  onHealthChanged,
  onSitesChanged,
  onUptimeChanged,
  siteConnect,
  siteList,
  uptimeList,
  vaultStatus,
} from "./core";
import type { AppInfo } from "./generated/AppInfo";
import type { SiteView } from "./generated/SiteView";
import type { VaultView } from "./generated/VaultView";
import { ErrorNote } from "./Note";
import { everything, type Login, onlyChip } from "./search";
import { SiteBrowser } from "./SiteBrowser";
import { SitePage } from "./SitePage";
import { TabBar } from "./TabBar";
import { unsaved } from "./unsaved";
import { Updates } from "./Updates";
import { useAction } from "./useAction";
import { useBySite } from "./useBySite";
import { useSoftware } from "./useSoftware";
import { useTabs } from "./useTabs";
import { VaultGate } from "./VaultGate";

export function App() {
  const [info, setInfo] = useState<AppInfo>();
  const [vault, setVault] = useState<VaultView>();
  const [sites, setSites] = useState<SiteView[]>();
  const [search, setSearch] = useState(everything);
  /** The site that was just added, with the server that was typed for it. */
  const [newest, setNewest] = useState<{ id: string; login: Login }>();
  const tabs = useTabs();
  const software = useSoftware();
  const backups = useBySite(backupOverview, onBackupEnded);
  const updates = useBySite(autoUpdatesOverview, onAutoUpdatesChanged);
  const uptime = useBySite(uptimeList, onUptimeChanged);
  const health = useBySite(healthList, onHealthChanged);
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
    () =>
      sites?.map((site) => ({
        ...site,
        software: software.sites.get(site.id),
        backup: backups.get(site.id),
        updates: updates.get(site.id),
        uptime: uptime.get(site.id),
        health: health.get(site.id),
      })),
    [sites, software.sites, backups, updates, uptime, health],
  );

  if (failure) {
    return (
      <main className="mx-auto grid max-w-xl gap-4 p-8">
        <h1 className="text-title font-semibold">WPKeep</h1>
        <ErrorNote>{failure}</ErrorNote>
        {info?.updates && <Updates />}
      </main>
    );
  }

  // A tab can wait for a site that was just added, or outlive a removed one.
  const opened = tabs.open.flatMap((id) => listed?.find((site) => site.id === id) ?? []);
  const active = opened.find((site) => site.id === tabs.active)?.id;

  function open(id: string) {
    tabs.show(id);
    const status = sites?.find((site) => site.id === id)?.status;
    if (status === "registered" || status === "offline") void run(() => siteConnect(id));
  }

  function close(id: string) {
    const ask = unsaved.get(id);
    if (!ask) return tabs.close(id);
    tabs.show(id);
    ask();
  }

  return (
    <div className="flex h-dvh flex-col">
      <TabBar sites={opened} active={active} onOpen={tabs.show} onClose={close} />
      {vault && <VaultGate vault={vault} onChange={readVault} />}
      <ClaudeRequests />
      {error && (
        <div className="px-4 pt-4">
          <ErrorNote>{error}</ErrorNote>
        </div>
      )}
      {!listed && <p className="m-auto text-ink-muted">Loading your sites…</p>}

      {listed && (
        <SiteBrowser
          sites={listed}
          software={software}
          search={search}
          onSearch={setSearch}
          onOpen={open}
          onAdded={(id, login) => {
            if (login) setNewest({ id, login });
            tabs.show(id);
          }}
          hidden={active !== undefined}
        >
          {info && <p className="meta px-2.5">WPKeep {info.version}</p>}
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
          login={site.id === newest?.id ? newest.login : undefined}
          readSoftware={software.readAll}
          onFind={(chip) => {
            setSearch(onlyChip(chip));
            tabs.show();
          }}
        />
      ))}
    </div>
  );
}
