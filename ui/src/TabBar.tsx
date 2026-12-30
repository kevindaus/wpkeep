import type { SiteView } from "./generated/SiteView";
import { Icon } from "./Icon";
import { environmentIcons } from "./Tile";
import { needsAttention } from "./words";

interface Props {
  sites: SiteView[];
  /** The site in front, or nothing for the list of sites. */
  active: string | undefined;
  onOpen: (site?: string) => void;
  onClose: (site: string) => void;
}

/** The list of sites always comes first, then one tab for each opened site. */
export function TabBar({ sites, active, onOpen, onClose }: Props) {
  return (
    <header className="titlebar">
      <Icon name="keep" className="text-titlebar-accent" />
      <nav className="tabs" aria-label="Open sites">
        <div className={active ? "tab shrink-0" : "tab tab-current shrink-0"}>
          <button className="tab-open" aria-current={!active && "page"} onClick={() => onOpen()}>
            <Icon name="grid" className="icon-sm" />
            Sites
          </button>
        </div>
        {sites.map((site) => (
          <div key={site.id} className={site.id === active ? "tab tab-current" : "tab"}>
            <button
              className="tab-open"
              aria-current={site.id === active && "page"}
              title={site.name}
              onClick={() => onOpen(site.id)}
            >
              {site.status === "testing" ? (
                <Icon name="spinner" className="icon-sm spin" />
              ) : (
                <Icon
                  name={needsAttention(site.status) ? "alert" : environmentIcons[site.environment]}
                  className="icon-sm"
                />
              )}
              <span className="truncate">{site.name}</span>
            </button>
            <button
              className="tab-close"
              aria-label={`Close ${site.name}`}
              onClick={() => onClose(site.id)}
            >
              <Icon name="close" className="icon-sm" />
            </button>
          </div>
        ))}
      </nav>
    </header>
  );
}
