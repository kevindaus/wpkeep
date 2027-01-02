import { useEffect, useState } from "react";

import { profileAdd, profileUpdate, profileFindSites, sftpLikeSsh } from "./core";
import type { FoundFolderView } from "./generated/FoundFolderView";
import type { ProfileView } from "./generated/ProfileView";
import type { SiteView } from "./generated/SiteView";
import { ErrorNote } from "./Note";
import { SshForm } from "./SshForm";
import { useAction } from "./useAction";
import { count, hasSsh } from "./words";

/** Adds SFTP to a site. One that has SSH needs no second login. */
export function SftpSetup({ site, onClose }: { site: SiteView; onClose: () => void }) {
  const [asksForServer, setAsksForServer] = useState(!hasSsh(site));
  const { busy, error, run } = useAction();

  if (asksForServer) {
    return (
      <SshForm
        kind="sftp"
        save={(settings) => profileAdd(site.id, "sftp", settings)}
        onClose={onClose}
      />
    );
  }
  return (
    <div className="notice">
      <h3 className="heading">Connect over SFTP</h3>
      <p>
        WPKeep works with the site's files over SFTP, and only inside the site's own folder. It can
        use the server and login of this site's SSH connection. Both keep their own copy, so
        changing one doesn't change the other.
      </p>
      {error && <ErrorNote>{error}</ErrorNote>}
      <div className="toolbar">
        <button
          className="btn btn-primary"
          disabled={busy}
          onClick={async () => {
            if (await run(() => sftpLikeSsh(site.id))) onClose();
          }}
        >
          {busy ? "Working…" : "Use the SSH login"}
        </button>
        <button className="btn" disabled={busy} onClick={() => setAsksForServer(true)}>
          Use another login
        </button>
        <button className="btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </div>
  );
}

/** Finds WordPress on the server, so that nobody has to know the folder. */
export function FolderChoice({ profile }: { profile: ProfileView }) {
  const [found, setFound] = useState<FoundFolderView[]>();
  const { busy, error, run } = useAction();
  const look = () => run(async () => setFound(await profileFindSites(profile.id)));
  // Connecting over SSH already looked, and there was more than one answer.
  const looksAtOnce = profile.kind === "ssh" && !profile.settings.path;
  useEffect(() => {
    if (looksAtOnce) void look();
    // Once is enough. The button looks again.
  }, []);

  return (
    <section className="notice" aria-label="Site folder">
      <h3 className="heading">Which folder is the site in?</h3>
      {found ? (
        <p role="status">
          {found.length > 0
            ? `WPKeep found WordPress in ${count(found.length, "folder")}. Choose the one of this site.`
            : "WPKeep found no WordPress. Enter the folder under Change connection. Your host's control panel shows it."}
        </p>
      ) : (
        <p>WPKeep can look for WordPress in the folders that this login can see.</p>
      )}
      {found && found.length > 0 && (
        <ul className="grid gap-2">
          {found.map(({ folder, wordpress_version }) => (
            <li key={folder} className="flex flex-wrap items-center gap-3">
              <span className="min-w-0 flex-1 basis-40 wrap-anywhere">
                {folder}
                {wordpress_version && (
                  <span className="text-ink-muted">, WordPress {wordpress_version}</span>
                )}
              </span>
              <button
                className="btn"
                aria-label={`Use ${folder}`}
                disabled={busy}
                onClick={() =>
                  run(() =>
                    profileUpdate(profile.id, { ...profile.settings, path: folder }, profile.enabled),
                  )
                }
              >
                Use this
              </button>
            </li>
          ))}
        </ul>
      )}
      {error && <ErrorNote>{error}</ErrorNote>}
      <button
        className={found ? "btn" : "btn btn-primary"}
        disabled={busy}
        onClick={look}
      >
        {busy ? "Working…" : found ? "Look again" : "Look for WordPress"}
      </button>
    </section>
  );
}
