import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState } from "react";

import { Icon, type IconName } from "./Icon";

interface Props {
  label: string;
  icon: IconName;
  children: (close: () => void) => ReactNode;
}

/** A button that opens a small list below it. */
export function Menu({ label, icon, children }: Props) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!open) return;
    const leave = (event: Event) => {
      if (!box.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", leave);
    document.addEventListener("focusin", leave);
    return () => {
      document.removeEventListener("pointerdown", leave);
      document.removeEventListener("focusin", leave);
    };
  }, [open]);

  function close() {
    setOpen(false);
    button.current?.focus();
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key !== "Escape" || !open) return;
    event.stopPropagation();
    close();
  }

  return (
    <div className="relative" ref={box} onKeyDown={onKeyDown}>
      <button
        ref={button}
        className="btn btn-quiet btn-icon"
        aria-label={label}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Icon name={icon} />
      </button>
      {open && <div className="menu top-10 right-0">{children(close)}</div>}
    </div>
  );
}
