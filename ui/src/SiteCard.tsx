import { Badge } from "./Badge";
import { asksForSoftware, asksForTag, foundSoftware, type ListedSite, type Search } from "./search";
import { environments, needsAttention, statuses } from "./words";

const notes = { inactive: "Inactive: ", parent: "Parent: " };

interface Props {
  site: ListedSite;
  search: Search;
  /** Nothing when sites can't be selected. */
  selected: boolean | undefined;
  onSelect: () => void;
  onOpen: () => void;
  /** Nothing while something else is going on. */
  onChange: (() => void) | undefined;
}

/** One site in the list. */
export function SiteCard({ site, search, selected, onSelect, onOpen, onChange }: Props) {
  // The tags that were searched for come first, so that they are never cut off.
  const tags = site.tags
    .map((tag) => ({ tag, found: asksForTag(search, tag) }))
    .sort((a, b) => Number(b.found) - Number(a.found));
  const software = asksForSoftware(search) ? foundSoftware(site, search) : [];
  const broken = site.software?.problem;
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
            {broken && (
              <span className="status offline" title={broken}>
                WordPress doesn't start
              </span>
            )}
            {site.environment !== "production" && !site.tags.includes(site.environment) && (
              <span>{environments[site.environment]}</span>
            )}
            {software.map(({ value, name, version, note }) => (
              <span key={value}>
                {/* First, because the end can be cut off. */}
                {note && notes[note]}
                {name} {version}
              </span>
            ))}
            {software.length === 0 && tags.map(({ tag, found }) =>
              found ? <mark key={tag}>{tag}</mark> : <span key={tag}>{tag}</span>,
            )}
          </small>
        </span>
      </button>
      <button className="icon" aria-label={`Change ${site.name}`} disabled={!onChange} onClick={onChange}>
        ✎
      </button>
    </li>
  );
}
