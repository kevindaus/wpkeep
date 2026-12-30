import { type FormEvent, useState } from "react";

import type { Environment } from "./generated/Environment";
import type { SiteForm } from "./generated/SiteForm";
import type { SiteView } from "./generated/SiteView";
import { allTags, CategoryField, type Labels, noLabels, TagsField } from "./LabelFields";
import { useAction } from "./useAction";
import { environments } from "./words";

interface Props {
  site?: SiteView;
  others: SiteView[];
  /** What a new site starts with. */
  labels?: Labels;
  save: (details: SiteForm) => Promise<unknown>;
  onClose: () => void;
}

/** Adds a site, or changes one. */
export function SiteEditor({ site, others, labels: start = noLabels, save, onClose }: Props) {
  const [details, setDetails] = useState<Omit<SiteForm, "category" | "tags">>({
    name: site?.name ?? "",
    url: site?.url ?? "https://",
    environment: site?.environment ?? "production",
    linked_site: site?.linked_site ?? null,
  });
  const [labels, setLabels] = useState<Labels>(
    site ? { category: site.category ?? "", tags: site.tags, typed: "" } : start,
  );
  const { busy, error, run } = useAction();
  const change = (part: Partial<typeof details>) => setDetails({ ...details, ...part });

  async function submit(event: FormEvent) {
    event.preventDefault();
    const form = { ...details, category: labels.category || null, tags: allTags(labels) };
    if (await run(() => save(form))) onClose();
  }

  return (
    <form className="notice" onSubmit={submit}>
      <h2>{site ? "Change site" : "Add a site"}</h2>
      <label>
        Name
        <input
          required
          autoFocus
          maxLength={100}
          value={details.name}
          onChange={(event) => change({ name: event.target.value })}
        />
      </label>
      <label>
        Address
        <input
          required
          type="url"
          value={details.url}
          onChange={(event) => change({ url: event.target.value })}
        />
      </label>
      <label>
        Environment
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
      </label>
      <CategoryField labels={labels} sites={others} onChange={setLabels} />
      <TagsField labels={labels} sites={others} onChange={setLabels} />
      {others.length > 0 && (
        <label>
          Related site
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
        </label>
      )}
      {error && <p role="alert">{error}</p>}
      <div className="actions">
        <button disabled={busy}>{site ? "Save changes" : "Add site"}</button>
        <button type="button" className="plain" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}
