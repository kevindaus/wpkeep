import { type ReactNode, useState } from "react";

import { ChangeSites } from "./ChangeSites";
import { type Change, plan, type SoftwareChip } from "./changes";
import { hue } from "./Badge";
import { siteAdd, siteUpdate } from "./core";
import { LabelManySites } from "./LabelManySites";
import { ReadSoftware } from "./ReadSoftware";
import {
  asksForSoftware,
  type Chip,
  everything,
  findSites,
  isEmpty,
  type ListedSite,
  mostUsed,
  onlyChip,
  sameChip,
  type Search,
  sitesInQuestion,
} from "./search";
import { SearchBox } from "./SearchBox";
import { SiteCard } from "./SiteCard";
import { SiteEditor } from "./SiteEditor";
import type { SoftwareReader } from "./useSoftware";
import { count } from "./words";

interface Props {
  sites: ListedSite[];
  software: SoftwareReader;
  search: Search;
  onSearch: (search: Search) => void;
  onOpen: (site: string) => void;
  /** A new site has no connection yet, so it is only shown. */
  onAdded: (site: string) => void;
  hidden: boolean;
  /** Shown below the filters. */
  children: ReactNode;
}

/** WordPress can't switch a theme off, only use another one. */
const verbs = {
  plugin: ["update", "activate", "deactivate"],
  theme: ["update", "activate"],
} as const;
const verbNames = { update: "Update", activate: "Activate", deactivate: "Deactivate" };

type Panel = "add" | { change: string } | { label: Search } | { act: Change; sites: ListedSite[] };

/** The list of sites, with everything that helps to find one. */
export function SiteBrowser({
  sites,
  software: reader,
  search,
  onSearch,
  onOpen,
  onAdded,
  hidden,
  children,
}: Props) {
  const [panel, setPanel] = useState<Panel>();
  /** Sites are changing. Their results must stay in view. */
  const [changing, setChanging] = useState(false);
  // Belongs to one search. A new one starts without a selection, so that
  // nothing out of sight can be changed.
  const [selection, setSelection] = useState({ search, ids: [] as string[] });

  const shown = findSites(sites, search);
  const searching = !isEmpty(search);
  const canSelect = searching && shown.length > 0;
  const ids = selection.search === search ? selection.ids : [];
  const selected = shown.filter((site) => ids.includes(site.id));
  const close = () => setPanel(undefined);
  const labelling = typeof panel === "object" && "label" in panel;

  function select(ids: string[]) {
    setSelection({ search, ids });
    if (ids.length === 0 && labelling) close();
  }

  const categories = mostUsed(sites.flatMap((site) => site.category ?? []))
    .filter(([name]) => name.toLowerCase().includes(search.text.trim().toLowerCase()))
    .sort(([a], [b]) => a.localeCompare(b));
  const edited =
    typeof panel === "object" &&
    "change" in panel &&
    sites.find((site) => site.id === panel.change);
  const preset = (kind: Chip["kind"]) =>
    search.chips.filter((chip) => chip.kind === kind).map((chip) => chip.value);

  const filter = (name: string, chip?: Chip) => (
    <button
      key={name}
      className="filter"
      aria-pressed={
        chip
          ? search.chips.some((other) => sameChip(other, chip))
          : search.chips.length === 0
      }
      onClick={() => onSearch(chip ? onlyChip(chip) : everything)}
    >
      <span>{name}</span> <small>{findSites(sites, chip ? onlyChip(chip) : everything).length}</small>
    </button>
  );

  const software = search.chips.filter(
    (chip): chip is SoftwareChip => chip.kind === "plugin" || chip.kind === "theme",
  );
  /** The number is how many of the selected sites it would change. */
  function action(act: Change, name: string) {
    const uses = selected.filter((site) => "goal" in plan(site, act)).length;
    const label = [verbNames[act.verb], name].filter(Boolean);
    return (
      <button
        key={label.join(" ") + JSON.stringify(act.target)}
        disabled={changing || uses === 0}
        onClick={() => setPanel({ act, sites: selected })}
      >
        {label.join(" ")} ({uses})
      </button>
    );
  }

  return (
    <div className="browser" hidden={hidden}>
      <aside className="side">
        <nav aria-label="Filters">
          {filter("All sites")}
          {filter("Needs attention", { kind: "attention", value: "" })}
          {filter("No category", { kind: "category", value: "" })}
          {sites.some((site) => site.tags.length > 0) && <h2>Tags</h2>}
          {mostUsed(sites.flatMap((site) => site.tags)).map(([tag]) =>
            filter(tag, { kind: "tag", value: tag }),
          )}
        </nav>
        <div className="foot">{children}</div>
      </aside>

      <main aria-label="Sites">
        <header className="find">
          <SearchBox search={search} sites={sites} onChange={onSearch} />
          <button disabled={changing} onClick={() => setPanel("add")}>Add site</button>
        </header>

        <div className="results">
          {search.chips.length === 0 && categories.length > 0 && (
            <section aria-label="Categories">
              <h2>Categories</h2>
              <ul className="cards">
                {categories.map(([name, uses]) => (
                  <li key={name} className="card">
                    <button
                      className="open"
                      onClick={() => onSearch(onlyChip({ kind: "category", value: name }))}
                    >
                      <span aria-hidden="true" className={`badge folder ${hue(name)}`} />
                      <span>
                        <strong>{name}</strong>
                        <small>{count(uses, "site")}</small>
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          )}

          <div className="row">
            <h1 aria-live="polite">{searching ? `${count(shown.length, "site")} found` : "Sites"}</h1>
            {canSelect && (
              <label className="choice">
                <input
                  type="checkbox"
                  checked={selected.length === shown.length}
                  onChange={() =>
                    select(selected.length === shown.length ? [] : shown.map((site) => site.id))
                  }
                />
                Select all {shown.length}
              </label>
            )}
          </div>
          {asksForSoftware(search) && sites.length > 0 && (
            <ReadSoftware sites={sitesInQuestion(sites, search)} all={sites} software={reader} />
          )}
          {sites.length === 0 && <p>No sites yet. Add your first one.</p>}
          {sites.length > 0 && shown.length === 0 && (
            <p>
              {asksForSoftware(search)
                ? "No site that WPKeep has read has this."
                : "No site matches. Check the spelling, or clear the search."}
            </p>
          )}
          <ul className="cards" aria-label="Found sites">
            {shown.map((site) => (
              <SiteCard
                key={site.id}
                site={site}
                search={search}
                selected={canSelect ? ids.includes(site.id) : undefined}
                onSelect={() =>
                  select(
                    ids.includes(site.id)
                      ? ids.filter((id) => id !== site.id)
                      : [...ids, site.id],
                  )
                }
                onOpen={() => onOpen(site.id)}
                onChange={changing ? undefined : () => setPanel({ change: site.id })}
              />
            ))}
          </ul>
        </div>

        {selected.length > 0 && (
          <div className="selection" role="region" aria-label="Selected sites">
            <strong>{selected.length} selected</strong>
            {software.map((chip) =>
              verbs[chip.kind].map(
                (verb) => action({ verb, target: chip }, software.length > 1 ? chip.label : ""),
              ),
            )}
            {action({ verb: "deactivate", target: "all" }, "all plugins")}
            <button disabled={changing} onClick={() => setPanel({ label: search })}>
              Tags and category
            </button>
            <button className="plain" onClick={() => select([])}>
              Clear
            </button>
          </div>
        )}
      </main>

      {panel === "add" && (
        <aside className="panel" aria-label="Add a site">
          <SiteEditor
            others={sites}
            labels={{ category: preset("category")[0] ?? "", tags: preset("tag"), typed: "" }}
            save={async (details) => onAdded(await siteAdd(details))}
            onClose={close}
          />
        </aside>
      )}
      {edited && (
        <aside className="panel" aria-label="Change site" key={edited.id}>
          <SiteEditor
            site={edited}
            others={sites.filter((site) => site.id !== edited.id)}
            save={(details) => siteUpdate(edited.id, details)}
            onClose={close}
          />
        </aside>
      )}
      {labelling && panel.label === search && selected.length > 0 && (
        <aside className="panel" aria-label="Tags and category">
          <LabelManySites selected={selected} sites={sites} onClose={close} />
        </aside>
      )}
      {typeof panel === "object" && "act" in panel && (
        <aside
          className="panel"
          aria-label="Change several sites"
          // Another choice starts from the beginning.
          key={JSON.stringify([panel.act, panel.sites.map((site) => site.id)])}
        >
          <ChangeSites
            change={panel.act}
            sites={panel.sites}
            read={reader.read}
            onClose={close}
            onRunning={setChanging}
          />
        </aside>
      )}
    </div>
  );
}
