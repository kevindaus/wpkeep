import { useState } from "react";

import { ConnectionLog } from "./ConnectionLog";
import { credentialDelete, profileRemove, profileTest, profileUpdate } from "./core";
import type { ProfileView } from "./generated/ProfileView";
import { Icon } from "./Icon";
import { LoginForm } from "./LoginForm";
import { ErrorNote } from "./Note";
import { SshForm } from "./SshForm";
import { HostKeyCheck, OtherSiteCheck } from "./TrustChecks";
import { useAction } from "./useAction";
import { kindName, profileState } from "./words";

/** One way to reach a site. */
export function ProfileRow({ profile, paused }: { profile: ProfileView; paused: boolean }) {
  // A connection without a login can't do anything, so ask for it at once.
  const [open, setOpen] = useState<"login" | "settings" | undefined>(
    profile.has_credential ? undefined : "login",
  );
  const [showLog, setShowLog] = useState(false);
  const { busy, error, run } = useAction();
  const name = kindName(profile.kind);
  const problem = profile.enabled ? profile.last_error : null;
  const asksAboutServer = problem === "HOST_KEY_UNKNOWN" || problem === "HOST_KEY_CHANGED";
  const asksAboutSite = problem === "IDENTITY_MISMATCH";
  const toggle = (part: typeof open) => setOpen(open === part ? undefined : part);

  return (
    <li className="stat gap-3">
      <div className="flex flex-wrap items-center gap-3">
        <Icon name="server" className="text-ink-muted" />
        <div className="min-w-0 flex-1 basis-40 wrap-anywhere">
          <p className="font-semibold">{name}</p>
          <p className="text-ink-muted">{profileState(profile)}</p>
        </div>
        <div className="toolbar">
          <button
            className="btn"
            aria-label={`Test ${name}`}
            disabled={busy || paused || !profile.enabled || !profile.has_credential}
            onClick={() => {
              setShowLog(true);
              void run(() => profileTest(profile.id));
            }}
          >
            {busy ? "Working…" : "Test"}
          </button>
          <button
            className="btn"
            aria-expanded={showLog}
            onClick={() => setShowLog(!showLog)}
          >
            {showLog ? "Hide log" : "Show log"}
          </button>
          <button className="btn" onClick={() => toggle("login")}>
            {profile.has_credential ? "Change login" : "Add login"}
          </button>
          {profile.kind === "ssh" && (
            <button className="btn" onClick={() => toggle("settings")}>
              Change connection
            </button>
          )}
          {profile.has_credential && (
            <button
              className="btn"
              disabled={busy}
              onClick={() => run(() => credentialDelete(profile.id))}
            >
              Delete login
            </button>
          )}
          <button
            className="btn"
            disabled={busy}
            onClick={() =>
              run(() => profileUpdate(profile.id, profile.settings, !profile.enabled))
            }
          >
            {profile.enabled ? "Turn off" : "Turn on"}
          </button>
          <button
            className="btn"
            aria-label={`Remove ${name}`}
            disabled={busy}
            onClick={() => run(() => profileRemove(profile.id))}
          >
            Remove
          </button>
        </div>
      </div>
      {open === "login" && (
        <LoginForm
          profile={profile}
          onSetUpKey={() => setShowLog(true)}
          onClose={() => setOpen(undefined)}
        />
      )}
      {open === "settings" && (
        <SshForm
          settings={profile.settings}
          save={(settings) => profileUpdate(profile.id, settings, profile.enabled)}
          onClose={() => setOpen(undefined)}
        />
      )}
      {asksAboutServer && <HostKeyCheck profile={profile} />}
      {asksAboutSite && <OtherSiteCheck profile={profile} />}
      {showLog && <ConnectionLog profile={profile.id} name={name} />}
      {/* The state above already explains what these two ask about. */}
      {error && error !== profile.problem && <ErrorNote>{error}</ErrorNote>}
    </li>
  );
}
