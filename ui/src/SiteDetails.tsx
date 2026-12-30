import type { ThemeState } from "./generated/ThemeState";
import { Icon, type IconName } from "./Icon";
import type { Software } from "./search";
import { count } from "./words";

const themeStates: Record<ThemeState, string> = {
  active: "Active",
  parent: "Needed by the active theme",
  inactive: "Inactive",
};

interface Row {
  key: string;
  name: string;
  version: string;
  state: string;
  update: string | null;
}

const Newer = ({ version }: { version: string | null }) =>
  version ? (
    <span className="badge">{version} available</span>
  ) : (
    <span className="text-ink-muted">None known</span>
  );

/** One number of the summary, with the updates below it. */
function Figure({ name, icon, value, updates }: {
  name: string;
  icon: IconName;
  value: string;
  updates: string;
}) {
  return (
    <section className="stat" aria-label={name}>
      <h2 className="flex items-center gap-2 font-medium text-ink-muted">
        <Icon name={icon} />
        {name}
      </h2>
      <p className="text-title font-semibold wrap-anywhere">{value}</p>
      <p>
        {updates ? (
          <span className="badge">{updates}</span>
        ) : (
          <span className="status">No updates known</span>
        )}
      </p>
    </section>
  );
}

function List({ title, kind, rows }: { title: string; kind: string; rows: Row[] }) {
  // What needs updating comes first. The rest keeps its order.
  const sorted = [...rows].sort((a, b) => Number(b.update !== null) - Number(a.update !== null));
  return (
    <section aria-label={title}>
      <h2 className="heading mb-2.5">{title}</h2>
      {rows.length === 0 ? (
        <p className="text-ink-muted">None are installed.</p>
      ) : (
        <div className="overflow-x-auto">
          <table className="table">
            <thead>
              <tr>
                <th scope="col">{kind}</th>
                <th scope="col">Version</th>
                <th scope="col">Update</th>
                <th scope="col">State</th>
              </tr>
            </thead>
            <tbody>
              {sorted.map(({ key, name, version, state, update }) => (
                <tr key={key}>
                  <td className="font-medium">{name}</td>
                  <td className="tabular-nums">{version || "Not given"}</td>
                  <td>
                    <Newer version={update} />
                  </td>
                  <td>{state}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

const updates = (rows: { update: string | null }[]) => {
  const newer = rows.filter((row) => row.update !== null).length;
  return newer > 0 ? `${count(newer, "update")} available` : "";
};

/** What a site runs, and what is out of date. All of it is text that the site
 * chose. */
export function SiteDetails({ software: { info, plugins, themes } }: { software: Software }) {
  return (
    <>
      <div className="grid gap-3 md:grid-cols-3">
        {info && (
          <Figure
            name="WordPress"
            icon="core"
            value={info.wordpress_version}
            updates={info.wordpress_update ? `${info.wordpress_update} available` : ""}
          />
        )}
        <Figure name="Plugins" icon="plug" value={`${plugins.length} installed`} updates={updates(plugins)} />
        <Figure name="Themes" icon="theme" value={`${themes.length} installed`} updates={updates(themes)} />
      </div>
      {info && (
        <p className="text-ink-muted">
          PHP {info.php_version}
          {info.php_source === "command_line" && " (command line, the website may differ)"}
          {info.multisite && ", multisite"}
        </p>
      )}
      <List
        title="Installed plugins"
        kind="Plugin"
        rows={plugins.map(({ file, active, ...plugin }) => ({
          ...plugin,
          key: file,
          state: active ? "Active" : "Inactive",
        }))}
      />
      <List
        title="Installed themes"
        kind="Theme"
        rows={themes.map(({ folder, state, ...theme }) => ({
          ...theme,
          key: folder,
          state: themeStates[state],
        }))}
      />
    </>
  );
}
