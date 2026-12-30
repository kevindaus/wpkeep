import { type KeyboardEvent, useId, useRef, useState } from "react";

import { Icon } from "./Icon";
import {
  asLogin,
  chipName,
  everything,
  isEmpty,
  type ListedSite,
  type Login,
  type Search,
  suggest,
  type Suggestion,
} from "./search";
import { count } from "./words";

interface Props {
  search: Search;
  sites: ListedSite[];
  onChange: (search: Search) => void;
  /** Goes to the one site that is meant, if it is clear which. */
  onConnect: (() => void) | undefined;
  /** Someone typed `user@server`. */
  onLogin: (login: Login) => void;
  /** Sites are changing. */
  locked: boolean;
}

/** One box for everything. Tab turns a suggestion into a chip. */
export function SearchBox({ search, sites, onChange, onConnect, onLogin, locked }: Props) {
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [chosen, setChosen] = useState(0);
  const { chips, text } = search;
  const options = open ? suggest(sites, search) : [];
  const login = asLogin(text);
  const act = login ? () => onLogin(login) : onConnect;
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
    if (event.key === "Enter" && !option?.sites && !event.nativeEvent.isComposing) {
      event.preventDefault();
      if (!locked) act?.();
      return;
    }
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
      <Icon name="search" className="text-ink-muted" />
      {chips.map((chip, index) => (
        <button
          key={`${chip.kind}:${chip.value}`}
          className="chip"
          aria-label={`Remove ${chipName(chip)}`}
          onClick={() => removeChip(index)}
        >
          <span className="truncate">{chipName(chip)}</span>
          <Icon name="close" className="size-3" />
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
            : "Find a site, plugin: name, or user@server to add one"
        }
        value={text}
        onChange={(event) => change({ chips, text: event.target.value })}
        onFocus={() => setOpen(true)}
        onBlur={() => setOpen(false)}
        onKeyDown={onKeyDown}
      />
      {!isEmpty(search) && (
        <button
          className="btn btn-quiet btn-icon"
          aria-label="Clear the search"
          onClick={() => {
            onChange(everything);
            input.current?.focus();
          }}
        >
          <Icon name="close" className="icon-sm" />
        </button>
      )}
      <button className={act ? "btn btn-primary" : "btn"} disabled={!act || locked} onClick={act}>
        {login ? "Add site" : "Connect"}
      </button>
      <ul id={`${id}-list`} role="listbox" aria-label="Suggestions" className="menu" hidden={options.length === 0}>
        {options.map((option, index) => (
          <li
            key={option.key}
            id={`${id}-${index}`}
            role="option"
            className="menu-item"
            aria-selected={index === at}
            // The box keeps the focus.
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => change(option.search)}
          >
            <span className="truncate">{option.label}</span>
            <small className="meta">
              {option.sites && count(option.sites, "site")}
              {index === at && <kbd className="kbd">Tab</kbd>}
            </small>
          </li>
        ))}
      </ul>
    </div>
  );
}
