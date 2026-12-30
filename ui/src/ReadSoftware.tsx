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
}

const canRead = (site: ListedSite) => !whyNotNow(site);

/** Says what a plugin or theme search can't know, and reads it if asked. */
export function ReadSoftware({ sites, all, software: { reading, error, readMany, stop } }: Props) {
  if (reading?.running) {
    return (
      <div className="note mb-3 items-center" role="status">
        <Icon name="spinner" className="spin" />
        <p className="flex-1">
          Reading plugins and themes: {reading.finished} of {count(reading.total, "site")}.
        </p>
        <button className="btn" onClick={stop}>
          Stop
        </button>
      </div>
    );
  }

  const unread = sites.filter((site) => !site.software);
  const ready = (unread.length > 0 ? unread : sites).filter(canRead);
  const blocked = unread.length - unread.filter(canRead).length;
  const oldest = sites.flatMap((site) => site.software?.read_at ?? []).sort()[0];
  const name = (id: string) => all.find((site) => site.id === id)?.name ?? "A removed site";

  return (
    <div className="note mb-3 items-center">
      <Icon name="plug" />
      <div className="min-w-0 flex-1">
        {unread.length > 0 ? (
          <p>
            {count(unread.length, "site")} can't be searched yet, because WPKeep hasn't read{" "}
            {unread.length === 1 ? "its" : "their"} plugins and themes.
            {blocked > 0 &&
              ` ${blocked} of them can't be read now: paused, without a login, or needing your attention first.`}
          </p>
        ) : (
          oldest && (
            <p>WPKeep read these plugins and themes on {new Date(oldest).toLocaleString()} or later.</p>
          )
        )}
        {error && <p role="alert" className="text-danger">{error}</p>}
        {reading && reading.failed.length > 0 && (
          <details>
            <summary>{count(reading.failed.length, "site")} couldn't be read</summary>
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
        <button className="btn" onClick={() => void readMany(ready.map((site) => site.id))}>
          {unread.length > 0 ? `Read ${count(ready.length, "site")}` : "Read again"}
        </button>
      )}
    </div>
  );
}
