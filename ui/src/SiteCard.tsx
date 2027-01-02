import type { KeyboardEvent, MouseEvent } from "react";

import { Icon } from "./Icon";
import { asksForSoftware, asksForTag, foundSoftware, healthProblems, type ListedSite, type Search } from "./search";
import { Tile } from "./Tile";
import { count, environments, needsAttention, statuses } from "./words";

const notes = { inactive: "Inactive: ", parent: "Parent: " };

interface Props {
  site: ListedSite;
  search: Search;
  selected: boolean;
  /** Keeps the checkbox in view, not only below the mouse. */
  showCheck: boolean;
  /** Sites are changing, so the selection stays as it is. */
  locked: boolean;
  /** Tab stops at one card. The arrow keys go to the others. */
  tabStop: boolean;
  onClick: (event: MouseEvent) => void;
  onMark: () => void;
  onOpen: () => void;
  onKeyDown: (event: KeyboardEvent) => void;
}

/** One site in the list. */
export function SiteCard(props: Props) {
  const { site, search, selected, showCheck, locked, tabStop } = props;
  // The tags that were searched for come first, so that they are never cut off.
  const tags = site.tags
    .map((tag) => ({ tag, found: asksForTag(search, tag) }))
    .sort((a, b) => Number(b.found) - Number(a.found));
  const software = asksForSoftware(search) ? foundSoftware(site, search) : [];
  const broken = site.software?.problem;
  const alarming = needsAttention(site.status);
  const unhealthy = healthProblems(site);
  const shown = [
    site.uptime?.state === "down" && (
      <span key="down" className="font-medium text-danger" title={site.uptime.problem ?? undefined}>
        Website is down
      </span>
    ),
    (alarming || site.paused) && (
      <span key="status" className={alarming ? "font-medium text-danger" : undefined}>
        {statuses[site.status]}
      </span>
    ),
    broken && (
      <span key="broken" className="font-medium text-danger" title={broken}>
        WordPress doesn't start
      </span>
    ),
    unhealthy > 0 && (
      <span key="health" className="font-medium text-danger">
        {count(unhealthy, "health problem")}
      </span>
    ),
    typeof site.updates?.stopped === "string" && (
      <span key="updates" className="font-medium text-danger" title={site.updates.stopped}>
        Automatic updates stopped
      </span>
    ),
    site.environment !== "production" && !site.tags.includes(site.environment) && (
      <span key="environment">{environments[site.environment]}</span>
    ),
    ...software.map(({ value, name, version, note }) => (
      <span key={`software ${value}`}>
        {/* First, because the end can be cut off. */}
        {note && notes[note]}
        {name} {version}
      </span>
    )),
    ...(software.length > 0
      ? []
      : tags.map(({ tag, found }) =>
          found ? <mark key={`tag ${tag}`}>{tag}</mark> : <span key={`tag ${tag}`}>{tag}</span>,
        )),
  ].filter(Boolean);

  return (
    <li
      className={`card ${selected ? "card-selected" : ""} ${showCheck ? "card-checks" : ""}`}
      aria-label={site.name}
    >
      <button
        className="card-open"
        data-site={site.id}
        title={site.url}
        aria-pressed={selected}
        aria-describedby="site-keys"
        tabIndex={tabStop ? 0 : -1}
        onClick={props.onClick}
        onDoubleClick={props.onOpen}
        onKeyDown={props.onKeyDown}
      >
        <Tile environment={site.environment} />
        <span className="card-text">
          <span>{site.name}</span>
          <span className="meta comma-list">{shown.length > 0 ? shown : "No tags"}</span>
        </span>
      </button>
      <label className="card-check">
        <input
          type="checkbox"
          className="check"
          aria-label={`Select ${site.name}`}
          tabIndex={tabStop ? 0 : -1}
          disabled={locked}
          checked={selected}
          onChange={props.onMark}
        />
      </label>
    </li>
  );
}

interface GroupProps {
  name: string;
  about: string;
  selected: boolean;
  onSelect: () => void;
  onOpen: () => void;
}

/** A group of sites, which works like a site: one click selects, two open. */
export function GroupCard({ name, about, selected, onSelect, onOpen }: GroupProps) {
  return (
    <li className={selected ? "card card-selected" : "card"}>
      <button
        className="card-open"
        aria-pressed={selected}
        aria-describedby="group-keys"
        onClick={onSelect}
        onDoubleClick={onOpen}
        onKeyDown={(event) => {
          if (event.key !== "Enter") return;
          event.preventDefault();
          onOpen();
        }}
      >
        <span className="tile">
          <Icon name="folder" />
        </span>
        <span className="card-text">
          <span>{name}</span>
          <span className="meta">{about}</span>
        </span>
      </button>
    </li>
  );
}
