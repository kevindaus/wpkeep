import { useEffect, useState } from "react";

type Read<T> = () => Promise<T[]>;
type Listen = (listener: () => void) => Promise<() => void>;

/** What WPKeep knows of each site, kept up to date. Empty until it is known.
 * `read` and `listen` must stay the same. */
export function useBySite<T extends { site: string }>(
  read: Read<T>,
  listen: Listen,
): ReadonlyMap<string, T> {
  const [sites, setSites] = useState<ReadonlyMap<string, T>>(new Map());

  useEffect(() => {
    let current = true;
    const update = () =>
      read().then(
        (all) => current && setSites(new Map(all.map((one) => [one.site, one]))),
        // The list works without it.
        () => {},
      );
    void update();
    const listening = listen(() => void update());
    return () => {
      current = false;
      void listening.then((stop) => stop());
    };
  }, [read, listen]);

  return sites;
}
