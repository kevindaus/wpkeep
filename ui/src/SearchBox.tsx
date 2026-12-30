import { type KeyboardEvent, useId, useRef, useState } from "react";

import {
  chipName,
  everything,
  isEmpty,
  type ListedSite,
  type Search,
  suggest,
  type Suggestion,
} from "./search";
import { count } from "./words";

interface Props {
  search: Search;
  sites: ListedSite[];
  onChange: (search: Search) => void;
}

/** One box for everything. Tab turns a suggestion into a chip. */
export function SearchBox({ search, sites, onChange }: Props) {
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [chosen, setChosen] = useState(0);
  const { chips, text } = search;
  const options = open ? suggest(sites, search) : [];
  const at = Math.min(chosen, options.length - 1);

  function change(next: Search) {
    setChosen(0);
    setOpen(true);
    onChange(next);
  }

  function removeChip(index: number) {
    onChange({ chips: chips.filter((_, other) => other !== index), text });
    input.current?.focus();
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === "Backspace" && text === "" && chips.length > 0) {
      event.preventDefault();
      removeChip(chips.length - 1);
      return;
    }
    const option: Suggestion | undefined = options[at];
    // With nothing to complete, every key does what it always does.
    if (!option || event.shiftKey || event.nativeEvent.isComposing) return;
    if (event.key === "ArrowDown") setChosen((at + 1) % options.length);
    else if (event.key === "ArrowUp") setChosen((at + options.length - 1) % options.length);
    else if (event.key === "Escape") setOpen(false);
    else if (event.key === "Tab" || (event.key === "Enter" && option.sites)) change(option.search);
    else return;
    event.preventDefault();
  }

  return (
    <div className="search" role="search">
      {chips.map((chip, index) => (
        <button
          key={`${chip.kind}:${chip.value}`}
          className="chip chosen"
          aria-label={`Remove ${chipName(chip)}`}
          onClick={() => removeChip(index)}
        >
          {chipName(chip)} ×
        </button>
      ))}
      <input
        ref={input}
        role="combobox"
        aria-label="Find a site"
        aria-autocomplete="list"
        aria-expanded={options.length > 0}
        aria-controls={`${id}-list`}
        aria-activedescendant={options.length > 0 ? `${id}-${at}` : undefined}
        autoComplete="off"
        spellCheck={false}
        placeholder={
          chips.length > 0
            ? "Add to the search"
            : "Find by name, tag or category, or type plugin: or theme:"
        }
        value={text}
        onChange={(event) => change({ chips, text: event.target.value })}
        onFocus={() => setOpen(true)}
        onBlur={() => setOpen(false)}
        onKeyDown={onKeyDown}
      />
      {!isEmpty(search) && (
        <button
          className="icon"
          aria-label="Clear the search"
          onClick={() => {
            onChange(everything);
            input.current?.focus();
          }}
        >
          ×
        </button>
      )}
      <ul id={`${id}-list`} role="listbox" aria-label="Suggestions" hidden={options.length === 0}>
        {options.map((option, index) => (
          <li
            key={option.key}
            id={`${id}-${index}`}
            role="option"
            aria-selected={index === at}
            // The box keeps the focus.
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => change(option.search)}
          >
            <span>{option.label}</span>
            <small>
              {option.sites && count(option.sites, "site")}
              {index === at && <kbd>Tab</kbd>}
            </small>
          </li>
        ))}
      </ul>
    </div>
  );
}
