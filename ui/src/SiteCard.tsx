import { Badge } from "./Badge";
import type { SiteView } from "./generated/SiteView";
import { asksForTag, type Search } from "./search";
import { environments, needsAttention, statuses } from "./words";

interface Props {
  site: SiteView;
  search: Search;
  /** Nothing when sites can't be selected. */
  selected: boolean | undefined;
  onSelect: () => void;
  onOpen: () => void;
  onChange: () => void;
}

/** One site in the list. */
export function SiteCard({ site, search, selected, onSelect, onOpen, onChange }: Props) {
  // The tags that were searched for come first, so that they are never cut off.
  const tags = site.tags
    .map((tag) => ({ tag, found: asksForTag(search, tag) }))
    .sort((a, b) => Number(b.found) - Number(a.found));
  const alarming = needsAttention(site.status);

  return (
    <li className={selected ? "card selected" : "card"} aria-label={site.name}>
      {selected !== undefined && (
        <label className="check">
          <input
            type="checkbox"
            aria-label={`Select ${site.name}`}
            checked={selected}
            onChange={onSelect}
          />
        </label>
      )}
      <button className="open" title={site.url} onClick={onOpen}>
        <Badge name={site.name} category={site.category} />
        <span>
          <strong>{site.name}</strong>
          <small>
            {(alarming || site.paused) && (
              <span className={`status ${site.status}`}>{statuses[site.status]}</span>
            )}
            {site.environment !== "production" && !site.tags.includes(site.environment) && (
              <span>{environments[site.environment]}</span>
            )}
            {tags.map(({ tag, found }) =>
              found ? <mark key={tag}>{tag}</mark> : <span key={tag}>{tag}</span>,
            )}
          </small>
        </span>
      </button>
      <button className="icon" aria-label={`Change ${site.name}`} onClick={onChange}>
        ✎
      </button>
    </li>
  );
}
