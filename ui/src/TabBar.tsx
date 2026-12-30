import { Badge } from "./Badge";
import type { SiteView } from "./generated/SiteView";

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
    <nav className="tabs" aria-label="Open sites">
      <button className="tab" aria-current={!active && "page"} onClick={() => onOpen()}>
        Sites
      </button>
      {sites.map((site) => (
        <div key={site.id} className={site.id === active ? "tab current" : "tab"}>
          <button
            aria-current={site.id === active && "page"}
            title={site.name}
            onClick={() => onOpen(site.id)}
          >
            <Badge name={site.name} category={site.category} />
            <span>{site.name}</span>
          </button>
          <button className="icon" aria-label={`Close ${site.name}`} onClick={() => onClose(site.id)}>
            ×
          </button>
        </div>
      ))}
    </nav>
  );
}
