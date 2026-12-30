import { useEffect, useState } from "react";

import { backupOverview, onBackupEnded } from "./core";
import type { SiteBackupView } from "./generated/SiteBackupView";

/** When each site was last backed up. Empty until it is known. */
export function useBackupOverview(): ReadonlyMap<string, SiteBackupView> {
  const [sites, setSites] = useState<ReadonlyMap<string, SiteBackupView>>(new Map());

  useEffect(() => {
    let current = true;
    const read = () =>
      backupOverview().then(
        (all) => current && setSites(new Map(all.map((one) => [one.site, one]))),
        // The list works without it, and a site's own page shows what is wrong.
        () => {},
      );
    void read();
    const listening = onBackupEnded(() => void read());
    return () => {
      current = false;
      void listening.then((stop) => stop());
    };
  }, []);

  return sites;
}
