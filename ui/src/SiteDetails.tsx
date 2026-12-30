import type { ThemeState } from "./generated/ThemeState";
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
  version ? <span className="newer">{version} available</span> : <>None known</>;

/** One number of the summary, with the updates below it. */
function Figure({ name, value, updates }: { name: string; value: string; updates: string }) {
  return (
    <section className="figure" aria-label={name}>
      <h2>{name}</h2>
      <p>{value}</p>
      {updates ? <span className="newer">{updates}</span> : <small>No updates known</small>}
    </section>
  );
}

function List({ title, kind, rows }: { title: string; kind: string; rows: Row[] }) {
  // What needs updating comes first. The rest keeps its order.
  const sorted = [...rows].sort((a, b) => Number(b.update !== null) - Number(a.update !== null));
  return (
    <section aria-label={title}>
      <h2>{title}</h2>
      {rows.length === 0 ? (
        <p>None are installed.</p>
      ) : (
        <div className="table">
          <table>
            <thead>
              <tr>
                <th>{kind}</th>
                <th>Version</th>
                <th>Update</th>
                <th>State</th>
              </tr>
            </thead>
            <tbody>
              {sorted.map(({ key, name, version, state, update }) => (
                <tr key={key}>
                  <td>{name}</td>
                  <td>{version || "Not given"}</td>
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
      <div className="figures">
        {info && (
          <Figure
            name="WordPress"
            value={info.wordpress_version}
            updates={info.wordpress_update ? `${info.wordpress_update} available` : ""}
          />
        )}
        <Figure name="Plugins" value={`${plugins.length} installed`} updates={updates(plugins)} />
        <Figure name="Themes" value={`${themes.length} installed`} updates={updates(themes)} />
      </div>
      {info && (
        <p>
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
