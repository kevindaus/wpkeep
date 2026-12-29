import type { PluginsListOutput } from "./generated/PluginsListOutput";
import type { SystemInfoOutput } from "./generated/SystemInfoOutput";

interface Props {
  info: SystemInfoOutput;
  plugins: PluginsListOutput["plugins"];
}

/** What a site runs. All of it is text that the site chose. */
export function SiteDetails({ info, plugins }: Props) {
  return (
    <section aria-label="Versions and plugins">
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
                  <td>{plugin.update ? `${plugin.update} available` : "None known"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
