import { type FormEvent, type ReactNode, useState } from "react";

import { Field } from "./Field";
import type { Environment } from "./generated/Environment";
import type { SiteForm } from "./generated/SiteForm";
import type { SiteView } from "./generated/SiteView";
import { allTags, CategoryField, type Labels, noLabels, TagsField } from "./LabelFields";
import { ErrorNote } from "./Note";
import { SheetHeader } from "./SheetHeader";
import { environmentIcons, Tile } from "./Tile";
import { useAction } from "./useAction";
import { environments } from "./words";

interface Props {
  site?: SiteView;
  others: SiteView[];
  /** What a new site starts with. */
  labels?: Labels;
  save: (details: SiteForm) => Promise<unknown>;
  /** Saved, or given up. */
  onClose: () => void;
  /** Shown above the form. */
  children?: ReactNode;
  /** Beside the list, the form is always there: this takes the place of saving
   * as long as nothing has changed. */
  details?: { status: ReactNode; onConnect: () => void; onHide: () => void };
}

const start = (site?: SiteView) => ({
  name: site?.name ?? "",
  url: site?.url ?? "https://",
  environment: site?.environment ?? "production",
  linked_site: site?.linked_site ?? null,
});

const labelsOf = (site: SiteView): Labels => ({
  category: site.category ?? "",
  tags: site.tags,
  typed: "",
});

/** Adds a site, or changes one. */
export function SiteEditor({ site, others, labels: first, save, onClose, children, details: beside }: Props) {
  const before = { form: start(site), labels: site ? labelsOf(site) : (first ?? noLabels) };
  // Nothing until the user changes something, so that news from the core shows.
  const [typed, setTyped] = useState<Omit<SiteForm, "category" | "tags">>();
  const [labelled, setLabels] = useState<Labels>();
  const details = typed ?? before.form;
  const labels = labelled ?? before.labels;
  const { busy, error, run } = useAction();
  const change = (part: Partial<typeof details>) => setTyped({ ...details, ...part });
  const changed = JSON.stringify([details, labels]) !== JSON.stringify([before.form, before.labels]);
  const idle = beside && !changed;

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (idle) return beside.onConnect();
    const form = { ...details, category: labels.category || null, tags: allTags(labels) };
    if (!(await run(() => save(form)))) return;
    if (beside) undo();
    onClose();
  }

  function undo() {
    setTyped(undefined);
    setLabels(undefined);
  }

  return (
    <form className="sheet" onSubmit={submit}>
      <SheetHeader
        title={beside && site ? site.name : site ? "Change site" : "Add a site"}
        tile={<Tile environment={details.environment} />}
        closeLabel={beside && "Close details"}
        onClose={beside?.onHide ?? onClose}
      >
        {beside?.status}
      </SheetHeader>
      <div className="sheet-body">
        {children}
        <section className="section">
          <Field label="Name" icon="pencil">
            <input
              required
              autoFocus={!beside}
              autoComplete="off"
              maxLength={100}
              value={details.name}
              onChange={(event) => change({ name: event.target.value })}
            />
          </Field>
          <Field label="Address" icon="link">
            <input
              required
              type="url"
              value={details.url}
              onChange={(event) => change({ url: event.target.value })}
            />
          </Field>
          <Field label="Environment" icon={environmentIcons[details.environment]}>
            <select
              value={details.environment}
              onChange={(event) => change({ environment: event.target.value as Environment })}
            >
              {Object.entries(environments).map(([value, name]) => (
                <option key={value} value={value}>
                  {name}
                </option>
              ))}
            </select>
          </Field>
          {others.length > 0 && (
            <Field label="Related site" icon="site">
              <select
                value={details.linked_site ?? ""}
                onChange={(event) => change({ linked_site: event.target.value || null })}
              >
                <option value="">None</option>
                {others.map((other) => (
                  <option key={other.id} value={other.id}>
                    {other.name}
                  </option>
                ))}
              </select>
            </Field>
          )}
        </section>
        <section className="section">
          <CategoryField labels={labels} sites={others} onChange={setLabels} />
          <TagsField labels={labels} sites={others} onChange={setLabels} />
        </section>
        {error && <ErrorNote>{error}</ErrorNote>}
      </div>
      <footer className="sheet-foot">
        <button className="btn btn-primary btn-block" disabled={busy}>
          {idle ? "Connect" : site ? "Save changes" : "Add site"}
        </button>
        {!idle && (
          <button type="button" className="btn" disabled={busy} onClick={beside ? undo : onClose}>
            {beside ? "Undo" : "Cancel"}
          </button>
        )}
      </footer>
    </form>
  );
}
