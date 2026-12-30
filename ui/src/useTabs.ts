import { useEffect, useState } from "react";

const KEY = "wpkeep.tabs";

interface Tabs {
  open: string[];
  /** Nothing when the list of sites is in front. */
  active?: string;
}

/** The tabs from last time. Anything unreadable counts as none. */
function saved(): Tabs {
  try {
    const { open, active } = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    if (!Array.isArray(open)) return { open: [] };
    const ids = open.filter((id) => typeof id === "string");
    return { open: ids, active: ids.includes(active) ? active : undefined };
  } catch {
    return { open: [] };
  }
}

/** The opened sites. They stay open after a restart. */
export function useTabs() {
  const [tabs, setTabs] = useState(saved);
  useEffect(() => localStorage.setItem(KEY, JSON.stringify(tabs)), [tabs]);

  return {
    ...tabs,
    show: (site?: string) =>
      setTabs(({ open }) => ({
        open: !site || open.includes(site) ? open : [...open, site],
        active: site,
      })),
    close: (site: string) =>
      setTabs(({ open, active }) => {
        const rest = open.filter((other) => other !== site);
        const next = open.indexOf(site);
        return { open: rest, active: active === site ? (rest[next] ?? rest[next - 1]) : active };
      }),
  };
}
