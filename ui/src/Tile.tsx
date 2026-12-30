import type { Environment } from "./generated/Environment";
import { Icon, type IconName } from "./Icon";

export const environmentIcons: Record<Environment, IconName> = {
  production: "site",
  staging: "staging",
  development: "development",
};

/** The kind of site, by icon and colour. The words stand beside it. */
export const Tile = ({ environment }: { environment: Environment }) => (
  <span className={`tile tile-${environment}`}>
    <Icon name={environmentIcons[environment]} />
  </span>
);
