import { type KeyboardEvent, useId } from "react";

import type { SiteView } from "./generated/SiteView";
import { Icon } from "./Icon";
import { mostUsed } from "./search";

export interface Labels {
  category: string;
  tags: string[];
  /** A tag that is typed but not added yet. */
  typed: string;
}

export const noLabels: Labels = { category: "", tags: [], typed: "" };

const tidy = (tag: string) => tag.trim().replace(/\s+/g, " ").toLowerCase();

/** All tags, with the one that is still being typed. */
export function allTags({ tags, typed }: Labels): string[] {
  return [...new Set([...tags, tidy(typed)])].filter(Boolean);
}

interface Props {
  labels: Labels;
  /** Where the suggestions come from. */
  sites: SiteView[];
  onChange: (labels: Labels) => void;
}

/** The core checks what is typed. */
export function CategoryField({ labels, sites, onChange }: Props) {
  const id = useId();
  const change = (category: string) => onChange({ ...labels, category });
  const categories = mostUsed(sites.flatMap((site) => site.category ?? []));

  return (
    <div className="field">
      <label className="field-label" htmlFor={id}>
        Group
      </label>
      <div className="field-box">
        <Icon name="folder" />
        <input
          id={id}
          maxLength={40}
          autoComplete="off"
          placeholder="Choose one, or type a new one"
          value={labels.category}
          onChange={(event) => change(event.target.value)}
        />
      </div>
      <div className="chips">
        {categories.slice(0, 8).map(([category]) => (
          <button
            key={category}
            type="button"
            className="chip chip-choice"
            aria-pressed={labels.category === category}
            onClick={() => change(labels.category === category ? "" : category)}
          >
            {category}
          </button>
        ))}
      </div>
    </div>
  );
}

export function TagsField({ labels, sites, onChange }: Props) {
  const id = useId();
  const change = (part: Partial<Labels>) => onChange({ ...labels, ...part });
  const add = (typed: string) => change({ tags: allTags({ ...labels, typed }), typed: "" });
  const unused = mostUsed(sites.flatMap((site) => site.tags)).filter(
    ([tag]) => !labels.tags.includes(tag) && tag.includes(tidy(labels.typed)),
  );

  function onKeyDown(event: KeyboardEvent) {
    // Enter adds the tag. Only an empty field lets it save the form.
    if ((event.key === "Enter" && labels.typed.trim()) || event.key === ",") {
      event.preventDefault();
      add(labels.typed);
    }
  }

  return (
    <div className="field">
      <label className="field-label" htmlFor={id}>
        Tags
      </label>
      <div className="chips">
        {labels.tags.map((tag) => (
          <button
            key={tag}
            type="button"
            className="chip chip-choice"
            aria-label={`Remove tag ${tag}`}
            onClick={() => change({ tags: labels.tags.filter((other) => other !== tag) })}
          >
            {tag}
            <Icon name="close" className="size-3" />
          </button>
        ))}
      </div>
      <div className="field-box">
        <Icon name="tag" />
        <input
          id={id}
          maxLength={40}
          autoComplete="off"
          placeholder="Type a tag and press Enter"
          value={labels.typed}
          onChange={(event) => change({ typed: event.target.value })}
          onKeyDown={onKeyDown}
        />
      </div>
      <div className="chips">
        {unused.slice(0, 8).map(([tag]) => (
          <button
            key={tag}
            type="button"
            className="chip chip-choice"
            aria-label={`Add tag ${tag}`}
            onClick={() => add(tag)}
          >
            <Icon name="plus" className="size-3" />
            {tag}
          </button>
        ))}
      </div>
    </div>
  );
}
