import type { ReactNode, RefObject } from "react";

import { Icon } from "./Icon";

interface Props {
  title: string;
  tile?: ReactNode;
  /** A line below the title. */
  children?: ReactNode;
  heading?: RefObject<HTMLHeadingElement | null>;
  closeLabel?: string;
  onClose?: () => void;
}

/** The top of the panel beside the list. */
export function SheetHeader({ title, tile, children, heading, closeLabel, onClose }: Props) {
  return (
    <header className="sheet-head">
      {tile}
      <div className="min-w-0 flex-1">
        <h2 className="heading wrap-anywhere outline-none" ref={heading} tabIndex={-1}>
          {title}
        </h2>
        {children}
      </div>
      {onClose && (
        <button
          type="button"
          className="btn btn-quiet btn-icon"
          aria-label={closeLabel ?? "Close"}
          onClick={onClose}
        >
          <Icon name="close" />
        </button>
      )}
    </header>
  );
}
