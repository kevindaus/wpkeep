import { type KeyboardEvent, type MouseEvent, type ReactNode, useRef, useState } from "react";

import { AutoUpdateSettings } from "./AutoUpdateSettings";
import { BackupSettings } from "./BackupSettings";
import { ClaudeAccess } from "./ClaudeAccess";
import { ChangeSites } from "./ChangeSites";
import { type Change, plan, type SoftwareChip } from "./changes";
import { siteAdd, siteUpdate } from "./core";
import { CronSettings } from "./CronSettings";
import { Icon, type IconName } from "./Icon";
import { LabelManySites } from "./LabelManySites";
import { Menu } from "./Menu";
import { ReadSoftware } from "./ReadSoftware";
import {
  asksForHealth,
  asksForSoftware,
  type Chip,
  everything,
  findSites,
  hasProblem,
  isEmpty,
  type ListedSite,
  type Login,
  mostUsed,
  onlyChip,
  sameChip,
  type Search,
  sitesInQuestion,
  updatesOf,
} from "./search";
import { SearchBox } from "./SearchBox";
import { SheetHeader } from "./SheetHeader";
import { GroupCard, SiteCard } from "./SiteCard";
import { SiteEditor } from "./SiteEditor";
import { SiteSummary, StatusLine } from "./SiteSummary";
import type { SoftwareReader } from "./useSoftware";
import { count } from "./words";

interface Props {
  sites: ListedSite[];
  software: SoftwareReader;
  search: Search;
  onSearch: (search: Search) => void;
  onOpen: (site: string) => void;
  /** A new site has no connection yet. `login` is where its server is, if known. */
  onAdded: (site: string, login?: Login) => void;
  hidden: boolean;
  /** Shown below the filters. */
  children: ReactNode;
}

/** WordPress can't switch a theme off, only use another one. */
const verbs = {
  plugin: ["update", "activate", "deactivate"],
  theme: ["update", "activate"],
} as const;
const verbNames = { update: "Update", activate: "Activate", deactivate: "Deactivate", backup: "Back up" };

const orders = {
  name: { name: "Name", by: (_: ListedSite) => 0 },
  updates: { name: "Most updates", by: updatesOf },
  attention: {
    name: "Needs attention first",
    by: (site: ListedSite) => Number(hasProblem(site)),
  },
};

type Panel =
  | { add?: Login }
  | { group: string }
  | { label: Search }
  | { backups: true }
  | { claude: true }
  | { updates: true }
  | { tasks: true }
  | { act: Change; sites: ListedSite[] };

/** The panel then lies over the list. */
const isNarrow = () => !window.matchMedia?.("(min-width: 1200px)").matches;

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
  // nothing out of sight can be changed. `marked` sites were chosen for an
  // action. Otherwise it is one site, to see its details.
  const [selection, setSelection] = useState({ search, ids: [] as string[], marked: false });
  const [current, setCurrent] = useState<string>();
  const [asList, setAsList] = useState(false);
  const [order, setOrder] = useState<keyof typeof orders>("name");
  const [showDetails, setShowDetails] = useState(true);
  const [drawer, setDrawer] = useState(false);
  const list = useRef<HTMLUListElement>(null);

  const { by } = orders[order];
  // Equal ones keep their order, which is by name.
  const shown = findSites(sites, search).sort((a, b) => by(b) - by(a));
  const searching = !isEmpty(search);
  const ids = selection.search === search ? selection.ids : [];
  const selected = shown.filter((site) => ids.includes(site.id));
  const marked = selection.marked && selected.length > 0;
  const only = !marked ? selected[0] : undefined;
  const close = () => setPanel(undefined);
  const labelling = panel !== undefined && "label" in panel;
  const tabStop = shown.find((site) => site.id === current)?.id ?? shown[0]?.id;

  function mark(ids: string[]) {
    if (changing) return;
    setSelection({ search, ids, marked: true });
    if (!labelling || ids.length === 0) close();
  }
  const toggle = (id: string) =>
    mark(ids.includes(id) ? ids.filter((other) => other !== id) : [...ids, id]);
  const markAll = () => mark(marked && selected.length === shown.length ? [] : shown.map((site) => site.id));

  function show(id: string) {
    if (changing) return;
    setSelection({ search, ids: [id], marked: false });
    close();
  }

  function clear() {
    if (changing) return;
    setSelection({ search, ids: [], marked: false });
    close();
  }

  function onCardClick(event: MouseEvent, id: string) {
    const from = shown.findIndex((site) => site.id === current);
    setCurrent(id);
    if (event.shiftKey && from >= 0) {
      const to = shown.findIndex((site) => site.id === id);
      const range = shown.slice(Math.min(from, to), Math.max(from, to) + 1);
      mark([...new Set([...ids, ...range.map((site) => site.id)])]);
    } else if (event.ctrlKey || event.metaKey) toggle(id);
    else show(id);
  }

  function onCardKey(event: KeyboardEvent, id: string) {
    const { key } = event;
    const held = event.ctrlKey || event.metaKey;
    const cards = [...(list.current?.querySelectorAll<HTMLElement>("[data-site]") ?? [])];
    const at = cards.findIndex((card) => card.dataset.site === id);
    const top = cards[0]?.getBoundingClientRect().top;
    const across = cards.filter((card) => card.getBoundingClientRect().top === top).length;
    const goals: Record<string, number> = {
      ArrowRight: at + 1,
      ArrowLeft: at - 1,
      ArrowDown: at + across,
      ArrowUp: at - across,
      Home: 0,
      End: cards.length - 1,
    };
    const goal = goals[key];
    if (goal !== undefined) {
      const card = cards[goal];
      if (card) {
        setCurrent(card.dataset.site);
        card.focus();
        // The panel could cover the card that has the focus.
        if (only && isNarrow()) clear();
      }
    } else if (key === "Enter") onOpen(id);
    else if (key === " " && held) toggle(id);
    else if (key === "a" && held && searching) mark(shown.map((site) => site.id));
    else return;
    event.preventDefault();
  }

  function closeDetails() {
    clear();
    list.current?.querySelector<HTMLElement>(`[data-site="${CSS.escape(tabStop ?? "")}"]`)?.focus();
  }

  const groups = mostUsed(sites.flatMap((site) => site.category ?? []))
    .filter(([name]) => name.toLowerCase().includes(search.text.trim().toLowerCase()))
    .sort(([a], [b]) => a.localeCompare(b));
  const tags = mostUsed(sites.flatMap((site) => site.tags));
  const preset = (kind: Chip["kind"]) =>
    search.chips.filter((chip) => chip.kind === kind).map((chip) => chip.value);
  const uses = (chip: Chip) => findSites(sites, onlyChip(chip)).length;
  const has = (chip: Chip) => search.chips.some((other) => sameChip(other, chip));
  const openGroup = (name: string) => {
    close();
    onSearch(onlyChip({ kind: "category", value: name }));
  };

  const filter = (icon: IconName, name: string, chip?: Chip) => (
    <button
      key={chip ? `${chip.kind} ${chip.value}` : ""}
      className="nav-item"
      aria-pressed={chip ? has(chip) : search.chips.length === 0}
      onClick={() => {
        setDrawer(false);
        onSearch(chip ? onlyChip(chip) : everything);
      }}
    >
      <Icon name={icon} />
      <span className="truncate">{name}</span>{" "}
      <span className="meta">{chip ? uses(chip) : sites.length}</span>
    </button>
  );

  const software = search.chips.filter(
    (chip): chip is SoftwareChip => chip.kind === "plugin" || chip.kind === "theme",
  );
  /** The number is how many of the selected sites it would change. */
  function action(act: Change, name: string) {
    const uses = selected.filter((site) => "goal" in plan(site, act)).length;
    const label = [verbNames[act.verb], name].filter(Boolean).join(" ");
    return (
      <button
        key={label + JSON.stringify(act.target)}
        className="btn"
        disabled={changing || uses === 0}
        onClick={() => setPanel({ act, sites: selected })}
      >
        {label} ({uses})
      </button>
    );
  }

  const selectAll = searching && shown.length > 0 && (
    <label className="choice px-1">
      <input
        type="checkbox"
        className="check"
        disabled={changing}
        ref={(box) => {
          if (box) box.indeterminate = marked && selected.length < shown.length;
        }}
        checked={marked && selected.length === shown.length}
        onChange={markAll}
      />
      Select all {shown.length}
    </label>
  );

  /** What is beside the list, and its name. */
  function beside(): { name: string; key: string; content: ReactNode } | undefined {
    if (panel && "act" in panel) {
      return {
        name: "Change several sites",
        // Another choice starts from the beginning.
        key: JSON.stringify([panel.act, panel.sites.map((site) => site.id)]),
        content: (
          <ChangeSites
            change={panel.act}
            sites={panel.sites}
            read={reader.read}
            onClose={close}
            onRunning={setChanging}
          />
        ),
      };
    }
    if (panel && "add" in panel) {
      return {
        name: "Add a site",
        key: "add",
        content: (
          <SiteEditor
            others={sites}
            labels={{ category: preset("category")[0] ?? "", tags: preset("tag"), typed: "" }}
            save={async (details) => onAdded(await siteAdd(details), panel.add)}
            onClose={close}
          />
        ),
      };
    }
    if (panel && "backups" in panel) {
      return {
        name: "Backup settings",
        key: "backups",
        content: <BackupSettings onClose={close} />,
      };
    }
    if (panel && "updates" in panel) {
      return {
        name: "Automatic updates",
        key: "updates",
        content: <AutoUpdateSettings sites={sites} onClose={close} />,
      };
    }
    if (panel && "tasks" in panel) {
      return {
        name: "Scheduled tasks",
        key: "tasks",
        content: <CronSettings onClose={close} />,
      };
    }
    if (panel && "claude" in panel) {
      return {
        name: "Claude",
        key: "claude",
        content: <ClaudeAccess sites={sites} onClose={close} />,
      };
    }
    if (labelling && panel.label === search && marked) {
      return {
        name: "Tags and group",
        key: "label",
        content: <LabelManySites selected={selected} sites={sites} onClose={close} />,
      };
    }
    if (panel && "group" in panel && groups.some(([name]) => name === panel.group)) {
      const members = findSites(sites, onlyChip({ kind: "category", value: panel.group }));
      const [attention, updates] = (["attention", "updates"] as const).map(
        (kind) => findSites(members, onlyChip({ kind, value: "" })).length,
      );
      return {
        name: "Group",
        key: `group ${panel.group}`,
        content: (
          <div className="sheet">
            <SheetHeader
              title={panel.group}
              tile={
                <span className="tile">
                  <Icon name="folder" />
                </span>
              }
              closeLabel="Close details"
              onClose={close}
            />
            <div className="sheet-body">
              <dl className="section facts">
                <dt>Sites</dt>
                <dd>{members.length}</dd>
                <dt>Need attention</dt>
                <dd>{attention}</dd>
                <dt>Have known updates</dt>
                <dd>{updates}</dd>
              </dl>
            </div>
            <footer className="sheet-foot">
              <button
                className="btn btn-primary btn-block"
                onClick={() => openGroup(panel.group)}
              >
                Show these sites
              </button>
            </footer>
          </div>
        ),
      };
    }
    if (only) {
      const { id } = only;
      return {
        name: "Details",
        key: id,
        content: (
          <SiteEditor
            site={only}
            others={sites.filter((site) => site.id !== id)}
            save={(details) => siteUpdate(id, details)}
            onClose={close}
            details={{
              status: <StatusLine site={only} />,
              onConnect: () => onOpen(id),
              onHide: closeDetails,
            }}
          >
            <SiteSummary site={only} />
          </SiteEditor>
        ),
      };
    }
    return undefined;
  }
  const side = beside();
  // Hiding is for details. A form or an action always shows.
  const isHidden = !showDetails && (!panel || "group" in panel || labelling);
  const cards = asList ? "cards-list" : "cards";

  return (
    <div
      className="relative flex min-h-0 flex-1"
      hidden={hidden}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || event.defaultPrevented) return;
        if (drawer) setDrawer(false);
        else if (only && !panel) closeDetails();
      }}
    >
      {drawer && (
        <div className="absolute inset-0 z-20 bg-scrim md:hidden" onClick={() => setDrawer(false)} />
      )}
      <aside className={drawer ? "sidebar sidebar-open" : "sidebar"}>
        <nav aria-label="Filters" className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)] content-start gap-0.5 overflow-y-auto p-2.5">
          {filter("site", "All sites")}
          {filter("alert", "Attention", { kind: "attention", value: "" })}
          {filter("check", "Health", { kind: "health", value: "" })}
          {filter("download", "Updates", { kind: "updates", value: "" })}
          {filter("archive", "Backup due", { kind: "no_backup", value: "" })}
          {filter("nofolder", "No group", { kind: "category", value: "" })}
          {tags.length > 0 && <h2 className="meta px-2.5 pt-4 pb-1 font-medium">Tags</h2>}
          {tags.map(([tag]) => filter("tag", tag, { kind: "tag", value: tag }))}
        </nav>
        <div className="sidebar-foot">
          <button
            className="nav-item"
            disabled={changing}
            onClick={() => {
              setDrawer(false);
              setPanel({ backups: true });
            }}
          >
            <Icon name="archive" />
            <span className="truncate">Backup settings</span>
          </button>
          <button
            className="nav-item"
            disabled={changing}
            onClick={() => {
              setDrawer(false);
              setPanel({ updates: true });
            }}
          >
            <Icon name="refresh" />
            <span className="truncate">Automatic updates</span>
          </button>
          <button
            className="nav-item"
            disabled={changing}
            onClick={() => {
              setDrawer(false);
              setPanel({ tasks: true });
            }}
          >
            <Icon name="clock" />
            <span className="truncate">Scheduled tasks</span>
          </button>
          <button
            className="nav-item"
            disabled={changing}
            onClick={() => {
              setDrawer(false);
              setPanel({ claude: true });
            }}
          >
            <Icon name="chat" />
            <span className="truncate">Claude</span>
          </button>
          {children}
        </div>
      </aside>

      <main aria-label="Sites" className="flex min-w-0 flex-1 flex-col">
        <div className="grid shrink-0 gap-3 bg-surface px-4 py-3 md:px-7.5">
          <div className="flex items-start gap-2">
            <button
              className="btn btn-quiet btn-icon md:hidden"
              aria-label="Filters"
              aria-expanded={drawer}
              onClick={() => setDrawer(!drawer)}
            >
              <Icon name="menu" />
            </button>
            <SearchBox
              search={search}
              sites={sites}
              locked={changing}
              onChange={onSearch}
              onConnect={
                only
                  ? () => onOpen(only.id)
                  : searching && shown.length === 1 && shown[0]
                    ? onOpen.bind(null, shown[0].id)
                    : undefined
              }
              onLogin={(login) => {
                onSearch(everything);
                setPanel({ add: login });
              }}
            />
          </div>

          <div className="flex items-start gap-2">
            {marked ? (
              <div className="toolbar" role="region" aria-label="Selected sites">
                <strong className="px-1 font-semibold">{selected.length} selected</strong>
                {selectAll}
                {software.map((chip) =>
                  verbs[chip.kind].map((verb) =>
                    action({ verb, target: chip }, software.length > 1 ? chip.label : ""),
                  ),
                )}
                {action({ verb: "update", target: "everything" }, "everything")}
                {action({ verb: "update", target: "wordpress" }, "WordPress")}
                {action({ verb: "deactivate", target: "all" }, "all plugins")}
                {action({ verb: "backup", target: "site" }, "")}
                <button
                  className="btn"
                  disabled={changing}
                  onClick={() => setPanel({ label: search })}
                >
                  Tags and group
                </button>
                <button className="btn btn-quiet" disabled={changing} onClick={clear}>
                  Clear
                </button>
              </div>
            ) : (
              <div className="toolbar">
                <button className="btn" disabled={changing} onClick={() => setPanel({ add: undefined })}>
                  <Icon name="plus" />
                  Add site
                </button>
                {selectAll}
              </div>
            )}
            {/* Many actions need the whole row. */}
            <div className="ml-auto flex shrink-0 items-center gap-1" hidden={marked}>
              <button
                className="btn btn-quiet btn-icon"
                aria-label={asList ? "Show as a grid" : "Show as a list"}
                onClick={() => setAsList(!asList)}
              >
                <Icon name={asList ? "grid" : "list"} />
              </button>
              {tags.length > 0 && (
                <Menu label="Filter by tag" icon="tag">
                  {() =>
                    tags.map(([tag]) => {
                      const chip: Chip = { kind: "tag", value: tag };
                      return (
                        <label key={tag} className="menu-item">
                          <input
                            type="checkbox"
                            className="check"
                            checked={has(chip)}
                            onChange={() =>
                              onSearch({
                                ...search,
                                chips: has(chip)
                                  ? search.chips.filter((other) => !sameChip(other, chip))
                                  : [...search.chips, chip],
                              })
                            }
                          />
                          <span className="truncate">{tag}</span>
                          <span className="meta ml-auto">{uses(chip)}</span>
                        </label>
                      );
                    })
                  }
                </Menu>
              )}
              <Menu label="Sort" icon="sort">
                {(close) =>
                  (Object.keys(orders) as (keyof typeof orders)[]).map((way) => (
                    <button
                      key={way}
                      className="menu-item"
                      aria-pressed={order === way}
                      onClick={() => {
                        setOrder(way);
                        close();
                      }}
                    >
                      {orders[way].name}
                      {order === way && <Icon name="check" className="ml-auto" />}
                    </button>
                  ))
                }
              </Menu>
              <button
                className="btn btn-quiet btn-icon hidden xl:inline-flex"
                aria-label={showDetails ? "Hide details" : "Show details"}
                aria-pressed={showDetails}
                onClick={() => setShowDetails(!showDetails)}
              >
                <Icon name="panel" />
              </button>
            </div>
          </div>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto px-4 pt-5 pb-10 md:px-7.5">
          {search.chips.length === 0 && groups.length > 0 && (
            <section aria-label="Groups" className="mb-6">
              <h2 className="heading mb-2.5">Groups</h2>
              <p id="group-keys" className="sr-only">
                Space shows the details. Enter shows the sites in it.
              </p>
              <ul className={cards}>
                {groups.map(([name, uses]) => (
                  <GroupCard
                    key={name}
                    name={name}
                    about={count(uses, "site")}
                    selected={panel !== undefined && "group" in panel && panel.group === name}
                    onSelect={() => {
                      if (changing) return;
                      clear();
                      setPanel({ group: name });
                    }}
                    onOpen={() => openGroup(name)}
                  />
                ))}
              </ul>
            </section>
          )}

          <h1 className="heading mb-2.5" aria-live="polite">
            {searching ? `${count(shown.length, "site")} found` : "Sites"}
          </h1>
          {asksForSoftware(search) && sites.length > 0 && (
            <ReadSoftware sites={sitesInQuestion(sites, search)} all={sites} software={reader} />
          )}
          {asksForHealth(search) && !asksForSoftware(search) && sites.length > 0 && (
            <ReadSoftware
              health
              sites={sitesInQuestion(sites, search)}
              all={sites}
              software={reader}
            />
          )}
          {shown.length === 0 && (
            <div className="empty">
              <Icon name={sites.length === 0 ? "site" : "search"} className="size-8 text-ink-muted" />
              <p className="heading">{sites.length === 0 ? "No sites yet" : "No site matches"}</p>
              <p className="text-ink-muted">
                {sites.length === 0
                  ? "Add your first one."
                  : asksForSoftware(search)
                    ? "No site that WPKeep has read has this."
                    : asksForHealth(search)
                      ? "WPKeep found nothing wrong with the sites that it has checked."
                    : "Check the spelling, or start with fewer words."}
              </p>
              {sites.length > 0 && (
                <button className="btn mt-1" onClick={() => onSearch(everything)}>
                  Show all sites
                </button>
              )}
            </div>
          )}
          <p id="site-keys" className="sr-only">
            Enter connects. Space shows the details. Control and Space selects several. Arrow keys
            move.
          </p>
          <ul className={cards} aria-label="Found sites" ref={list}>
            {shown.map((site) => (
              <SiteCard
                key={site.id}
                site={site}
                search={search}
                selected={ids.includes(site.id)}
                showCheck={searching || marked}
                locked={changing}
                tabStop={site.id === tabStop}
                onClick={(event) => onCardClick(event, site.id)}
                onMark={() => {
                  setCurrent(site.id);
                  toggle(site.id);
                }}
                onOpen={() => onOpen(site.id)}
                onKeyDown={(event) => onCardKey(event, site.id)}
              />
            ))}
          </ul>
        </div>
      </main>

      {side ? (
        <aside
          className={isHidden ? "panel xl:hidden" : "panel"}
          aria-label={side.name}
          key={side.key}
        >
          {side.content}
        </aside>
      ) : (
        // The column stays, so that the cards keep their places under the mouse.
        showDetails && (
          <aside className="panel panel-empty" aria-label="Details">
            <div className="empty m-auto">
              <Icon name="panel" className="size-8 text-ink-muted" />
              <p className="heading">
                {marked ? "What should happen to them?" : "No site selected"}
              </p>
              <p className="text-ink-muted">
                {marked
                  ? "Choose an action above the list. To change one plugin or theme, find it first with plugin: or theme:."
                  : "Click a site to see its details. Double-click it to connect."}
              </p>
            </div>
          </aside>
        )
      )}
    </div>
  );
}
