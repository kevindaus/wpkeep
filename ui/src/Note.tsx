import type { ReactNode } from "react";

import { Icon } from "./Icon";

/** Read out at once by a screen reader. */
export const ErrorNote = ({ children }: { children: ReactNode }) => (
  <div className="note note-error">
    <Icon name="alert" />
    <p role="alert">{children}</p>
  </div>
);

export const Warning = ({ children }: { children: ReactNode }) => (
  <div className="note note-warning">
    <Icon name="alert" />
    <p>{children}</p>
  </div>
);
