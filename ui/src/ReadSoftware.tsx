import { whyNotNow } from "./changes";
import { Icon } from "./Icon";
import type { ListedSite } from "./search";
import type { SoftwareReader } from "./useSoftware";
import { count } from "./words";

interface Props {
  /** The sites that the search is about, read or not. */
  sites: ListedSite[];
  all: ListedSite[];
  software: SoftwareReader;
  /** The search is about health, not about plugins and themes. */
  health?: boolean;
}

/** SFTP can't read WordPress, but the website can still be checked. */
const canCheck = ({ paused, status, profiles }: ListedSite) =>
  !paused &&
  status !== "action_needed" &&
  profiles.some((profile) => profile.enabled && profile.has_credential);

/** Says what a plugin or theme search can't know, and reads it if asked. */
export function ReadSoftware({ sites, all, software, health }: Props) {
  const { reading, error, readMany, stop } = software;
  if (reading?.running) {
    return (
      <div className="note mb-3 items-center" role="status">
        <Icon name="spinner" className="spin" />
        <p className="flex-1">
          {health ? "Checking" : "Reading plugins and themes"}: {reading.finished} of {count(reading.total, "site")}.
        </p>
        <button className="btn" onClick={stop}>
          Stop
        </button>
      </div>
    );
  }

  const canRead = (site: ListedSite) => (health ? canCheck(site) : !whyNotNow(site));
  const unread = sites.filter((site) => !(health ? site.health : site.software));
  const ready = (unread.length > 0 ? unread : sites).filter(canRead);
  const blocked = unread.length - unread.filter(canRead).length;
  const oldest = sites
    .flatMap((site) => (health ? site.health?.checked_at : site.software?.read_at) ?? [])
    .sort()[0];
  const when = oldest && new Date(oldest).toLocaleString();
  const name = (id: string) => all.find((site) => site.id === id)?.name ?? "A removed site";

  return (
    <div className="note mb-3 items-center">
      <Icon name={health ? "check" : "plug"} />
      <div className="min-w-0 flex-1">
        {unread.length > 0 ? (
          <p>
            {health
              ? `WPKeep hasn't checked ${count(unread.length, "site")} yet.`
              : `${count(unread.length, "site")} can't be searched yet, because WPKeep hasn't read ${unread.length === 1 ? "its" : "their"} plugins and themes.`}
            {blocked > 0 &&
              ` ${blocked} of them can't be ${health ? "checked" : "read"} now: paused, without a login, or needing your attention first.`}
          </p>
        ) : (
          when && (
            <p>
              WPKeep {health ? "checked these sites" : "read these plugins and themes"} on {when} or
              later.
            </p>
          )
        )}
        {error && <p role="alert" className="text-danger">{error}</p>}
        {reading && reading.failed.length > 0 && (
          <details>
            <summary>{count(reading.failed.length, "site")} couldn't be {health ? "checked" : "read"}</summary>
            <ul className="mt-1.5 grid gap-1 wrap-anywhere">
              {reading.failed.map(({ site, message }) => (
                <li key={site}>
                  <strong className="font-semibold">{name(site)}:</strong> {message}
                </li>
              ))}
            </ul>
          </details>
        )}
      </div>
      {ready.length > 0 && (
        <button className="btn" onClick={() => void readMany(ready)}>
          {unread.length > 0
            ? `${health ? "Check" : "Read"} ${count(ready.length, "site")}`
            : health
              ? "Check again"
              : "Read again"}
        </button>
      )}
    </div>
  );
}
