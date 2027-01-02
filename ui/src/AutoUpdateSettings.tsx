import { type FormEvent, useEffect, useId, useState } from "react";

import {
  autoUpdatesOverview,
  autoUpdatesSave,
  autoUpdatesSaveSite,
  autoUpdatesSettings,
  errorMessage,
  recoveryCode,
} from "./core";
import { Field } from "./Field";
import type { BackupSchedule } from "./generated/BackupSchedule";
import type { LeftOut } from "./generated/LeftOut";
import type { SiteUpdatesView } from "./generated/SiteUpdatesView";
import type { UpdateSettings as Settings } from "./generated/UpdateSettings";
import type { WordpressReleases } from "./generated/WordpressReleases";
import { Icon } from "./Icon";
import { ErrorNote, Warning } from "./Note";
import { RecoveryCode } from "./RecoveryCode";
import type { ListedSite } from "./search";
import { SheetHeader } from "./SheetHeader";
import { useAction } from "./useAction";
import { clock, count, days, hasSsh, rhythm } from "./words";

const releases: Record<WordpressReleases, string> = {
  none: "No",
  small: "Small releases, such as 7.0 to 7.0.1",
  all: "All releases, also 7.0 to 7.1",
};
const SUNDAY_NIGHT: BackupSchedule = { every: "week", day: 6, at: 120 };

/** Which settings count: none, those for all sites, or its own. */
type Mode = "off" | "shared" | "own";

interface Props {
  /** All sites, or the one that the settings are for. */
  sites: ListedSite[];
  /** Left out for the settings of all sites. */
  only?: ListedSite;
  onClose: () => void;
}

interface Draft {
  settings: Settings;
  mode: Mode;
  /** The ids of the sites to update. */
  covered: string[];
}

/** Why WPKeep can't update a site by itself. */
const whyNot = (site: ListedSite) => {
  if (!hasSsh(site)) return "Needs an SSH connection";
  if (site.software?.info?.multisite) return "A network of several sites";
  return undefined;
};

/** The plugins and themes that WPKeep knows from these sites. */
function known(sites: ListedSite[]): LeftOut[] {
  const all = new Map<string, LeftOut>();
  for (const { software } of sites) {
    for (const { file, name } of software?.plugins ?? []) {
      all.set(`plugin ${file}`, { kind: "plugin", name: file, label: name });
    }
    for (const { folder, name } of software?.themes ?? []) {
      all.set(`theme ${folder}`, { kind: "theme", name: folder, label: name });
    }
  }
  return [...all.values()].sort((a, b) => a.label.localeCompare(b.label));
}

const keyOf = ({ kind, name }: LeftOut) => `${kind} ${name}`;
const nameOf = ({ kind, label }: LeftOut) => (kind === "theme" ? `${label} (theme)` : label);

/** What WPKeep updates by itself, when, and on which sites. */
export function AutoUpdateSettings({ sites, only, onClose }: Props) {
  const [draft, setDraft] = useState<Draft>();
  const [views, setViews] = useState<ReadonlyMap<string, SiteUpdatesView>>(new Map());
  const [sharedIsOn, setSharedIsOn] = useState(false);
  const [filter, setFilter] = useState("");
  const [asks, setAsks] = useState(false);
  const [asksForCode, setAsksForCode] = useState(false);
  const [loadError, setLoadError] = useState<string>();
  const { busy, error, run } = useAction();
  const id = only?.id;
  const form = useId();

  useEffect(() => {
    let current = true;
    Promise.all([autoUpdatesSettings(id), autoUpdatesSettings(), autoUpdatesOverview()]).then(
      ([{ settings, is_own }, shared, overview]) => {
        if (!current) return;
        const isOn = settings.schedule.every !== "never";
        const covered = overview.filter((one) => one.is_covered).map((one) => one.site);
        setViews(new Map(overview.map((one) => [one.site, one])));
        setSharedIsOn(shared.settings.schedule.every !== "never");
        setDraft({
          settings: isOn ? settings : { ...settings, schedule: SUNDAY_NIGHT },
          mode: !isOn || (id && !covered.includes(id)) ? "off" : id && !is_own ? "shared" : "own",
          covered: id ? [id] : covered,
        });
      },
      (problem) => current && setLoadError(errorMessage(problem)),
    );
    return () => {
      current = false;
    };
  }, [id]);

  const change = (part: Partial<Draft>) => setDraft((old) => old && { ...old, ...part });
  const set = (part: Partial<Settings>) =>
    draft && change({ settings: { ...draft.settings, ...part } });

  const isOn = draft !== undefined && draft.mode !== "off";
  const chosen = sites.filter((site) => draft?.covered.includes(site.id));
  const live = chosen.filter((site) => site.environment === "production").length;
  const unsafe = chosen.filter((site) => views.get(site.id)?.can_put_back === false);
  const followsNothing = draft?.mode === "shared" && !sharedIsOn;
  const nothing =
    draft?.mode === "own" &&
    !draft.settings.plugins &&
    !draft.settings.themes &&
    draft.settings.wordpress === "none";
  const canSave = draft && !busy && !(isOn && (chosen.length === 0 || followsNothing || nothing));

  async function save() {
    if (!draft) return;
    const { settings, mode, covered } = draft;
    let needsCode = false;
    const isDone = await run(async () => {
      if (mode !== "off") {
        try {
          needsCode = !(await recoveryCode()).is_saved;
        } catch {
          needsCode = true;
        }
        if (needsCode) return;
      }
      if (id) await autoUpdatesSaveSite(id, mode === "own" ? settings : null, mode !== "off");
      else {
        const off: Settings = { ...settings, schedule: { every: "never" } };
        await autoUpdatesSave(mode === "off" ? off : settings, covered);
      }
    });
    if (needsCode) setAsksForCode(true);
    else if (isDone) onClose();
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    if (isOn && !asks) setAsks(true);
    else void save();
  }

  const schedule = draft?.settings.schedule;
  const choices = known(only ? [only] : sites).filter(
    (one) => !draft?.settings.never.some((other) => keyOf(other) === keyOf(one)),
  );
  const listed = sites.filter(({ name, url }) =>
    `${name} ${url}`.toLowerCase().includes(filter.trim().toLowerCase()),
  );
  const usable = listed.filter((site) => !whyNot(site)).map((site) => site.id);
  const own = chosen.filter((site) => views.get(site.id)?.is_own);

  const names =
    unsafe.length > 5 ? count(unsafe.length, "site") : unsafe.map((site) => site.name).join(", ");
  const warning = isOn && unsafe.length > 0 && (
    <Warning>
      No backup with plugins and themes is made before updates of {names}. If an update breaks
      something there, WPKeep can't put it back. You can change that in the backup settings.
    </Warning>
  );
  // What the user agrees to must be what is saved, so nothing can change then.
  const fields = draft && !asks && schedule && schedule.every !== "never" && (
    <>
      {only ? (
        <Field label="Automatic updates">
          <select
            value={draft.mode}
            onChange={(event) => change({ mode: event.target.value as Mode })}
          >
            <option value="off">Off for this site</option>
            <option value="shared">On, with the settings for all sites</option>
            <option value="own">On, with settings of its own</option>
          </select>
        </Field>
      ) : (
        <label className="choice">
          <input
            type="checkbox"
            className="check"
            checked={isOn}
            onChange={(event) => change({ mode: event.target.checked ? "own" : "off" })}
          />
          Install updates automatically
        </label>
      )}
      {followsNothing && (
        <p className="meta">
          Automatic updates are off in the settings for all sites. Switch them on there, or give
          this site settings of its own.
        </p>
      )}
      {!only && !isOn && own.length > 0 && (
        <p className="meta">
          {own.map((site) => site.name).join(", ")}{" "}
          {own.length === 1 ? "has settings of its own and follows" : "have settings of their own and follow"}{" "}
          those.
        </p>
      )}
      {draft.mode === "own" && (
        <>
          {(["plugins", "themes"] as const).map((what) => (
            <label key={what} className="choice">
              <input
                type="checkbox"
                className="check"
                checked={draft.settings[what]}
                onChange={(event) => set({ [what]: event.target.checked })}
              />
              {what === "plugins" ? "Plugins" : "Themes"}
            </label>
          ))}
          <Field label="WordPress">
            <select
              value={draft.settings.wordpress}
              onChange={(event) => set({ wordpress: event.target.value as WordpressReleases })}
            >
              {Object.entries(releases).map(([value, name]) => (
                <option key={value} value={value}>
                  {name}
                </option>
              ))}
            </select>
          </Field>
          {draft.settings.wordpress !== "none" && (
            <p className="meta">
              WPKeep can't go back to an old WordPress. If a new one breaks a site, the site stays
              broken until you repair it or restore its backup.
            </p>
          )}
          <Field label="When">
            <select
              value={schedule.every}
              onChange={(event) =>
                set({
                  schedule:
                    event.target.value === "day"
                      ? { every: "day", at: schedule.at }
                      : { every: "week", day: 6, at: schedule.at },
                })
              }
            >
              <option value="day">Every day</option>
              <option value="week">Every week</option>
            </select>
          </Field>
          {schedule.every === "week" && (
            <Field label="Day">
              <select
                value={schedule.day}
                onChange={(event) =>
                  set({ schedule: { ...schedule, day: Number(event.target.value) } })
                }
              >
                {days.map((day, number) => (
                  <option key={day} value={number}>
                    {day}
                  </option>
                ))}
              </select>
            </Field>
          )}
          <Field label="Time">
            <input
              type="time"
              required
              value={clock(schedule.at)}
              onChange={(event) => {
                const [hours, minutes] = event.target.value.split(":").map(Number);
                // Empty while the user is still typing.
                if (hours === undefined || minutes === undefined) return;
                set({ schedule: { ...schedule, at: hours * 60 + minutes } });
              }}
            />
          </Field>
          <p className="meta">
            This works while WPKeep is open. Updates that were missed start when you open WPKeep
            again.
          </p>
          <Field label="Never update">
            <select
              value=""
              disabled={choices.length === 0}
              onChange={(event) => {
                const one = choices.find((choice) => keyOf(choice) === event.target.value);
                if (one) set({ never: [...draft.settings.never, one] });
              }}
            >
              <option value="">
                {choices.length > 0 ? "Choose a plugin or theme" : "Nothing else is known"}
              </option>
              {choices.map((one) => (
                <option key={keyOf(one)} value={keyOf(one)}>
                  {nameOf(one)}
                </option>
              ))}
            </select>
          </Field>
          {draft.settings.never.length > 0 && (
            <ul className="chips" aria-label="Never updated">
              {draft.settings.never.map((one) => (
                <li key={keyOf(one)}>
                  <button
                    type="button"
                    className="chip"
                    aria-label={`Update ${nameOf(one)} again`}
                    onClick={() =>
                      set({ never: draft.settings.never.filter((other) => other !== one) })
                    }
                  >
                    {nameOf(one)}
                    <Icon name="close" className="size-3" />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
      {!only && isOn && (
        <fieldset className="grid grid-cols-[minmax(0,1fr)] gap-1.5">
          <legend className="field-label">Sites to update</legend>
          {sites.length > 10 && (
            <Field label="Find a site" icon="search">
              <input value={filter} onChange={(event) => setFilter(event.target.value)} />
            </Field>
          )}
          <label className="choice">
            <input
              type="checkbox"
              className="check"
              disabled={usable.length === 0}
              checked={usable.length > 0 && usable.every((id) => draft.covered.includes(id))}
              onChange={(event) =>
                change({
                  covered: event.target.checked
                    ? [...new Set([...draft.covered, ...usable])]
                    : draft.covered.filter((id) => !usable.includes(id)),
                })
              }
            />
            All {usable.length} that WPKeep can update
          </label>
          <ul className="grid max-h-72 overflow-y-auto">
            {listed.map((site) => {
              const isChosen = draft.covered.includes(site.id);
              const reason = whyNot(site) ?? (site.paused ? "Paused, so it waits" : undefined);
              return (
                <li key={site.id}>
                  <label className="choice">
                    <input
                      type="checkbox"
                      className="check"
                      disabled={!isChosen && whyNot(site) !== undefined}
                      checked={isChosen}
                      onChange={() =>
                        change({
                          covered: isChosen
                            ? draft.covered.filter((id) => id !== site.id)
                            : [...draft.covered, site.id],
                        })
                      }
                    />
                    <span>
                      {site.name}
                      <span className="meta">
                        {site.environment === "production" && ", live"}
                        {views.get(site.id)?.is_own && ", own settings"}
                        {reason && `, ${reason}`}
                      </span>
                    </span>
                  </label>
                </li>
              );
            })}
          </ul>
          <p className="meta">A site that you add to WPKeep later isn't updated until you choose it.</p>
        </fieldset>
      )}
      {warning}
    </>
  );

  const question = draft && asks && (
    <div className="notice" role="group" aria-label="Please confirm">
      <p>
        From now on, WPKeep logs in to {only ? only.name : count(chosen.length, "site")}
        {draft.mode === "own" && ` ${rhythm(draft.settings.schedule)}`} and installs updates without
        asking. {only ? (live > 0 ? "This is a live site." : "") : `${live} of them ${live === 1 ? "is" : "are"} live.`}{" "}
        If the update of a plugin or theme breaks a site, it puts the old version back from the
        backup it made before.
      </p>
      {!only && (
        <p className="max-h-40 overflow-y-auto wrap-anywhere">
          {chosen.map((site) => site.name).join(", ")}
        </p>
      )}
      {warning}
      {!only && own.length > 0 && (
        <p>Settings of their own count for {own.map((site) => site.name).join(", ")}.</p>
      )}
      <p>The first time, choose one site that isn't important.</p>
    </div>
  );
  const problems = (loadError ?? error) && <ErrorNote>{loadError ?? error}</ErrorNote>;
  const code = asksForCode && (
    <RecoveryCode
      onSaved={() => {
        setAsksForCode(false);
        void save();
      }}
      onClose={() => setAsksForCode(false)}
    />
  );
  const buttons = (
    <>
      <button
        form={form}
        className={only ? "btn btn-primary" : "btn btn-primary btn-block"}
        disabled={!canSave}
      >
        {asks ? "Update automatically" : isOn ? "Continue" : "Save settings"}
      </button>
      <button type="button" className="btn" onClick={asks ? () => setAsks(false) : onClose}>
        {asks ? "Back" : "Cancel"}
      </button>
    </>
  );

  // The code has a form of its own, which can't be inside this one.
  if (only) {
    return (
      <>
        {code}
        <form
          id={form}
          className="notice"
          aria-label="Automatic update settings"
          onSubmit={submit}
        >
          {fields}
          {question}
          {problems}
          <div className="toolbar">{buttons}</div>
        </form>
      </>
    );
  }
  return (
    <div className="sheet">
      <SheetHeader title="Automatic updates" onClose={onClose} />
      <div className="sheet-body">
        {code}
        <form id={form} className={asks ? undefined : "section"} onSubmit={submit}>
          {fields}
          {question}
        </form>
        {problems}
      </div>
      <footer className="sheet-foot">{buttons}</footer>
    </div>
  );
}
