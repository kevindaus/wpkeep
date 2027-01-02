import { Icon } from "./Icon";
import { ErrorNote } from "./Note";
import { findingsOf, healthProblems, type ListedSite, updatesOf } from "./search";
import { Uptime } from "./Uptime";
import { count, kindName, needsAttention, profileState, statuses } from "./words";

/** The state of the connection, in words and with an icon. */
export function StatusLine({ site: { status } }: { site: Pick<ListedSite, "status"> }) {
  const bad = needsAttention(status);
  return (
    <p className={`status ${bad ? "status-bad" : status === "ready" ? "status-ok" : ""}`}>
      {status === "testing" && <Icon name="spinner" className="icon-sm spin" />}
      {bad && <Icon name="alert" className="icon-sm" />}
      {status === "ready" && <Icon name="check" className="icon-sm" />}
      {statuses[status]}
    </p>
  );
}

/** What WPKeep knows about a site, before it is opened. */
export function SiteSummary({ site }: { site: ListedSite }) {
  const { software, profiles } = site;
  const updates = updatesOf(site);
  const findings = findingsOf(site).length;
  const problems = healthProblems(site);
  return (
    <>
      {site.uptime && <Uptime uptime={site.uptime} />}
      {software?.problem && <ErrorNote>{software.problem}</ErrorNote>}
      {software && (
        <section className="section" aria-label="WordPress">
          <div className="flex items-center gap-2.5">
            <Icon name="core" className="text-ink-muted" />
            <p className="min-w-0 flex-1">
              WordPress {software.info?.wordpress_version}
              <span className="meta block">
                {count(software.plugins.length, "plugin")}, {count(software.themes.length, "theme")}
              </span>
            </p>
            {updates > 0 && <span className="badge">{count(updates, "update")}</span>}
          </div>
        </section>
      )}
      {site.health && (
        <section className="section" aria-label="Health">
          <div className="flex items-center gap-2.5">
            <Icon name={problems > 0 ? "alert" : "check"} className="text-ink-muted" />
            <p className="min-w-0 flex-1">
              {findings > 0 ? count(findings, "health finding") : "No health problems found"}
              <span className="meta block">{new Date(site.health.checked_at).toLocaleString()}</span>
            </p>
            {problems > 0 && <span className="badge">{count(problems, "problem")}</span>}
          </div>
        </section>
      )}
      {site.backup && (
        <section className="section" aria-label="Backup">
          <div className="flex items-center gap-2.5">
            <Icon name="archive" className="text-ink-muted" />
            <p className="min-w-0 flex-1">
              {site.backup.last_at ? "Last backup" : "No backup yet"}
              {site.backup.last_at && (
                <span className="meta block">{new Date(site.backup.last_at).toLocaleString()}</span>
              )}
            </p>
          </div>
        </section>
      )}
      {profiles.map((profile) => (
        <section key={profile.id} className="section" aria-label="Connection">
          <div className="flex items-start gap-2.5">
            <Icon name="server" className="text-ink-muted" />
            <p className="min-w-0 flex-1 wrap-anywhere">
              {kindName(profile.kind)}
              {profile.settings.host && ` on ${profile.settings.host}`}
              <span className="meta block">{profileState(profile)}</span>
            </p>
          </div>
        </section>
      ))}
    </>
  );
}
