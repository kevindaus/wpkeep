import { type KeyboardEvent, useId } from "react";

import type { SiteView } from "./generated/SiteView";

export interface Labels {
  category: string;
  tags: string[];
  /** A tag that is typed but not added yet. */
  typed: string;
}

const tidy = (tag: string) => tag.trim().replace(/\s+/g, " ").toLowerCase();

/** All tags, with the one that is still being typed. */
export function allTags({ tags, typed }: Labels): string[] {
  return [...new Set([...tags, tidy(typed)])].filter(Boolean);
}

/** The most used come first. */
function mostUsed(labels: string[]): string[] {
  const uses = new Map<string, number>();
  for (const label of labels) uses.set(label, (uses.get(label) ?? 0) + 1);
  return [...uses].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).map(([label]) => label);
}

interface Props {
  labels: Labels;
  /** Where the suggestions come from. */
  sites: SiteView[];
  onChange: (labels: Labels) => void;
}

/** A category and tags. The core checks both. */
export function LabelFields({ labels, sites, onChange }: Props) {
  const id = useId();
  const change = (part: Partial<Labels>) => onChange({ ...labels, ...part });
  const add = (typed: string) => change({ tags: allTags({ ...labels, typed }), typed: "" });
  const categories = mostUsed(sites.flatMap((site) => site.category ?? []));
  const tags = mostUsed(sites.flatMap((site) => site.tags)).filter(
    (tag) => !labels.tags.includes(tag) && tag.includes(tidy(labels.typed)),
  );

  function onKeyDown(event: KeyboardEvent) {
    // Enter adds the tag. Only an empty field lets it save the form.
    if ((event.key === "Enter" && labels.typed.trim()) || event.key === ",") {
      event.preventDefault();
      add(labels.typed);
    }
  }

  return (
    <>
      <div className="field">
        <label htmlFor={`${id}-category`}>Category</label>
        <input
          id={`${id}-category`}
          maxLength={40}
          placeholder="Choose one, or type a new one"
          value={labels.category}
          onChange={(event) => change({ category: event.target.value })}
        />
        <div className="chips">
          {categories.slice(0, 8).map((category) => (
            <button
              key={category}
              type="button"
              className="chip"
              aria-pressed={labels.category === category}
              onClick={() => change({ category: labels.category === category ? "" : category })}
            >
              {category}
            </button>
          ))}
        </div>
      </div>
      <div className="field">
        <label htmlFor={`${id}-tags`}>Tags</label>
        <div className="chips">
          {labels.tags.map((tag) => (
            <button
              key={tag}
              type="button"
              className="chip chosen"
              aria-label={`Remove tag ${tag}`}
              onClick={() => change({ tags: labels.tags.filter((other) => other !== tag) })}
            >
              {tag} ×
            </button>
          ))}
        </div>
        <input
          id={`${id}-tags`}
          maxLength={40}
          autoComplete="off"
          placeholder="Type a tag and press Enter"
          value={labels.typed}
          onChange={(event) => change({ typed: event.target.value })}
          onKeyDown={onKeyDown}
        />
        <div className="chips">
          {tags.slice(0, 8).map((tag) => (
            <button
              key={tag}
              type="button"
              className="chip"
              aria-label={`Add tag ${tag}`}
              onClick={() => add(tag)}
            >
              + {tag}
            </button>
          ))}
        </div>
      </div>
    </>
  );
}
