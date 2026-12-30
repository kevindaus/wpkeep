import type { ReactNode } from "react";

import { Icon, type IconName } from "./Icon";

interface Props {
  label: string;
  icon?: IconName;
  /** One input or select. */
  children: ReactNode;
}

/** A labelled box. The browser puts the label and the input together. */
export const Field = ({ label, icon, children }: Props) => (
  <label className="field">
    <span className="field-label">{label}</span>
    <span className="field-box">
      {icon && <Icon name={icon} />}
      {children}
    </span>
  </label>
);
