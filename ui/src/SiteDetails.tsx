import type { PluginsListOutput } from "./generated/PluginsListOutput";
import type { SystemInfoOutput } from "./generated/SystemInfoOutput";
import type { ThemesListOutput } from "./generated/ThemesListOutput";
import type { ThemeState } from "./generated/ThemeState";

interface Props {
  info: SystemInfoOutput;
  plugins: PluginsListOutput["plugins"];
  themes: ThemesListOutput["themes"];
}

const themeStates: Record<ThemeState, string> = {
  active: "Active",
  parent: "Needed by the active theme",
  inactive: "Inactive",
};

const update = (version: string | null) => (version ? `${version} available` : "None known");

/** What a site runs. All of it is text that the site chose. */
export function SiteDetails({ info, plugins, themes }: Props) {
  return (
    <section aria-label="Versions, plugins and themes">
      <p>
        WordPress {info.wordpress_version}, PHP {info.php_version}
        {info.php_source === "command_line" && " (command line, the website may differ)"}
        {info.multisite && ", multisite"}
      </p>
      {plugins.length === 0 ? (
        <p>No plugins are installed.</p>
      ) : (
        <div className="table">
          <table>
            <thead>
              <tr>
                <th>Plugin</th>
                <th>Version</th>
                <th>State</th>
                <th>Update</th>
              </tr>
            </thead>
            <tbody>
              {plugins.map((plugin) => (
                <tr key={plugin.file}>
                  <td>{plugin.name}</td>
                  <td>{plugin.version || "Not given"}</td>
                  <td>{plugin.active ? "Active" : "Inactive"}</td>
                  <td>{update(plugin.update)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {themes.length === 0 ? (
        <p>No themes are installed.</p>
      ) : (
        <div className="table">
          <table>
            <thead>
              <tr>
                <th>Theme</th>
                <th>Version</th>
                <th>State</th>
                <th>Update</th>
              </tr>
            </thead>
            <tbody>
              {themes.map((theme) => (
                <tr key={theme.folder}>
                  <td>{theme.name}</td>
                  <td>{theme.version || "Not given"}</td>
                  <td>{themeStates[theme.state]}</td>
                  <td>{update(theme.update)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
