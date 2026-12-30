import { type FormEvent, useState } from "react";

import { siteUpdate } from "./core";
import type { SiteView } from "./generated/SiteView";
import { allTags, CategoryField, noLabels, TagsField } from "./LabelFields";
import { useAction } from "./useAction";
import { count } from "./words";

interface Props {
  selected: SiteView[];
  sites: SiteView[];
  onClose: () => void;
}

/** Adds tags to several sites, or puts them in one category. */
export function LabelManySites({ selected, sites, onClose }: Props) {
  const [labels, setLabels] = useState(noLabels);
  const [changesCategory, setChangesCategory] = useState(false);
  const { busy, error, run } = useAction();
  const added = allTags(labels);

  async function save() {
    // One by one. After an error, saving again is safe: it only repeats.
    for (const { id, name, url, environment, linked_site, category, tags } of selected) {
      await siteUpdate(id, {
        name,
        url,
        environment,
        linked_site,
        category: changesCategory ? labels.category || null : category,
        tags: [...new Set([...tags, ...added])],
      });
    }
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (await run(save)) onClose();
  }

  return (
    <form className="notice" onSubmit={submit}>
      <h2>Tags and category of {count(selected.length, "site")}</h2>
      <p>The tags are added. Tags that a site has already stay.</p>
      <TagsField labels={labels} sites={sites} onChange={setLabels} />
      <label className="choice">
        <input
          type="checkbox"
          checked={changesCategory}
          onChange={(event) => setChangesCategory(event.target.checked)}
        />
        Change the category too
      </label>
      {changesCategory && (
        <>
          <CategoryField labels={labels} sites={sites} onChange={setLabels} />
          {!labels.category.trim() && <p>Left empty, the sites get no category.</p>}
        </>
      )}
      {error && <p role="alert">{error} Some sites may have changed already.</p>}
      <div className="actions">
        <button disabled={busy || (added.length === 0 && !changesCategory)}>
          {busy ? "Saving…" : `Save on ${count(selected.length, "site")}`}
        </button>
        <button type="button" className="plain" disabled={busy} onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}
