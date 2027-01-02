import { useEffect, useRef, useState } from "react";

import {
  errorMessage,
  healthCheck,
  onSiteUpdatesChanged,
  operationCancel,
  softwareList,
  softwareRead,
} from "./core";
import type { ListedSite, Software } from "./search";
import { canReadSoftware } from "./words";

const AT_ONCE = 3;

export interface Reading {
  total: number;
  finished: number;
  /** Whether sites are still being read. */
  running: boolean;
  failed: { site: string; message: string }[];
}

/** The plugins and themes that WPKeep last read, and reading them again. */
export function useSoftware() {
  const [sites, setSites] = useState<ReadonlyMap<string, Software>>(new Map());
  const [reading, setReading] = useState<Reading>();
  const [error, setError] = useState<string>();
  /** The requests of the current round. Nothing once it was stopped. */
  const round = useRef<Set<string>>(undefined);

  useEffect(() => {
    const load = () =>
      softwareList().then(
        (saved) => {
          const known = saved.flatMap(({ site, info, plugins, themes, problem, read_at }) =>
            plugins && themes ? [[site, { info, plugins, themes, problem, read_at }] as const] : [],
          );
          setSites((read) => {
            const isOlder = ([site, { read_at }]: (typeof known)[number]) =>
              Date.parse(read.get(site)?.read_at ?? "") > Date.parse(read_at);
            return new Map([...read, ...known.filter((one) => !isOlder(one))]);
          });
        },
        (problem) => setError(errorMessage(problem)),
      );
    void load();
    // The core reads a site itself after it has updated it. A run says a lot,
    // and only the last word counts.
    let later: ReturnType<typeof setTimeout>;
    const listening = onSiteUpdatesChanged(() => {
      clearTimeout(later);
      later = setTimeout(() => void load(), 500);
    });
    return () => {
      clearTimeout(later);
      void listening.then((stop) => stop());
    };
  }, []);

  async function read(site: string, request: string): Promise<Software> {
    const software = await softwareRead(site, request);
    setSites((sites) => new Map(sites).set(site, software));
    return software;
  }

  /** Also checks the site's health. */
  async function readAll(site: string, request: string): Promise<void> {
    await read(site, request);
    await healthCheck(site, request);
  }

  /** A few sites at a time, each with its own result. A site without plugins
   * and themes to read is only checked. */
  async function readMany(sites: ListedSite[]) {
    if (round.current) return;
    const requests = new Set<string>();
    round.current = requests;
    setReading({ total: sites.length, finished: 0, running: true, failed: [] });
    const waiting = [...sites];

    async function work() {
      while (round.current === requests) {
        const site = waiting.shift();
        if (site === undefined) return;
        const request = crypto.randomUUID();
        requests.add(request);
        const failed: Reading["failed"] = [];
        try {
          await (canReadSoftware(site) ? readAll : healthCheck)(site.id, request);
        } catch (problem) {
          // Stopping is no failure.
          if (round.current !== requests) return;
          failed.push({ site: site.id, message: errorMessage(problem) });
        } finally {
          requests.delete(request);
        }
        setReading(
          (now) =>
            now && {
              ...now,
              finished: now.finished + 1,
              failed: [...now.failed, ...failed],
            },
        );
      }
    }
    await Promise.all(Array.from({ length: AT_ONCE }, work));
    round.current = undefined;
    setReading((now) => now && { ...now, running: false });
  }

  /** Reading changes nothing, so it can end at any moment. */
  function stop() {
    const requests = round.current;
    if (!requests) return;
    round.current = new Set();
    for (const request of requests) void operationCancel(request);
  }

  return { sites, reading, error, read, readAll, readMany, stop };
}

export type SoftwareReader = ReturnType<typeof useSoftware>;
