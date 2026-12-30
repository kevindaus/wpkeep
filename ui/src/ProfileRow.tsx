import { useState } from "react";

import { AgentDetails, RemoveAgent } from "./AgentDetails";
import { AgentPairing } from "./AgentSetup";
import { ConnectionLog } from "./ConnectionLog";
import { credentialDelete, profileRemove, profileTest, profileUpdate } from "./core";
import type { AgentRemovedView } from "./generated/AgentRemovedView";
import type { ProfileView } from "./generated/ProfileView";
import type { SiteView } from "./generated/SiteView";
import { FolderChoice } from "./SftpSetup";
import { Icon } from "./Icon";
import { LoginForm } from "./LoginForm";
import { ErrorNote } from "./Note";
import { SshForm } from "./SshForm";
import { HostKeyCheck, OtherSiteCheck } from "./TrustChecks";
import { useAction } from "./useAction";
import { isUnpaired, kindName, profileState } from "./words";

interface Props {
  profile: ProfileView;
  site: SiteView;
  /** The one that waits to be paired can't be used. */
  onNewAgent: () => void;
  onAgentRemoved: (removed: AgentRemovedView) => void;
}

/** One way to reach a site. */
export function ProfileRow({ profile, site, onNewAgent, onAgentRemoved }: Props) {
  // A connection without a login can't do anything, so ask for it at once.
  const isAgent = profile.kind === "agent";
  const isServer = profile.kind === "ssh" || profile.kind === "sftp";
  const unpaired = isUnpaired(profile);
  const [open, setOpen] = useState<"login" | "settings" | "details" | "remove" | undefined>(
    profile.has_credential || isAgent ? undefined : "login",
  );
  const [showLog, setShowLog] = useState(false);
  const { busy, error, run } = useAction();
  const name = kindName(profile.kind);
  const problem = profile.enabled ? profile.last_error : null;
  const asksAboutServer = problem === "HOST_KEY_UNKNOWN" || problem === "HOST_KEY_CHANGED";
  const asksForFolder = problem === "INVALID_INPUT" && profile.kind === "sftp" && !open;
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
          {!unpaired && (
            <button
              className="btn"
              aria-label={`Test ${name}`}
              disabled={busy || site.paused || !profile.enabled || !profile.has_credential}
              onClick={() => {
                setShowLog(true);
                void run(() => profileTest(profile.id));
              }}
            >
              {busy ? "Working…" : "Test"}
            </button>
          )}
          <button
            className="btn"
            aria-expanded={showLog}
            onClick={() => setShowLog(!showLog)}
          >
            {showLog ? "Hide log" : "Show log"}
          </button>
          {isAgent && profile.state === "ok" && profile.enabled && (
            <button className="btn" onClick={() => toggle("details")}>
              {open === "details" ? "Hide details" : "Show details"}
            </button>
          )}
          {!isAgent && (
            <button className="btn" onClick={() => toggle("login")}>
              {profile.has_credential ? "Change login" : "Add login"}
            </button>
          )}
          {isServer && (
            <button className="btn" onClick={() => toggle("settings")}>
              Change connection
            </button>
          )}
          {profile.has_credential && !isAgent && (
            <button
              className="btn"
              disabled={busy}
              onClick={() => run(() => credentialDelete(profile.id))}
            >
              Delete login
            </button>
          )}
          {!unpaired && (
            <button
              className="btn"
              disabled={busy}
              onClick={() =>
                run(() => profileUpdate(profile.id, profile.settings, !profile.enabled))
              }
            >
              {profile.enabled ? "Turn off" : "Turn on"}
            </button>
          )}
          <button
            className="btn"
            aria-label={`Remove ${name}`}
            disabled={busy}
            onClick={() => (isAgent ? toggle("remove") : void run(() => profileRemove(profile.id)))}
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
      {open === "settings" && isServer && (
        <SshForm
          kind={profile.kind === "sftp" ? "sftp" : "ssh"}
          settings={profile.settings}
          save={(settings) => profileUpdate(profile.id, settings, profile.enabled)}
          onClose={() => setOpen(undefined)}
        />
      )}
      {open === "details" && <AgentDetails profile={profile} />}
      {open === "remove" ? (
        <RemoveAgent
          profile={profile}
          onRemoved={onAgentRemoved}
          onClose={() => setOpen(undefined)}
        />
      ) : (
        unpaired && <AgentPairing profile={profile} site={site} onStartAgain={onNewAgent} />
      )}
      {asksAboutServer && <HostKeyCheck profile={profile} />}
      {asksForFolder && <FolderChoice profile={profile} />}
      {asksAboutSite && <OtherSiteCheck profile={profile} />}
      {showLog && <ConnectionLog profile={profile.id} name={name} />}
      {/* The state above already explains what these two ask about. */}
      {error && error !== profile.problem && <ErrorNote>{error}</ErrorNote>}
    </li>
  );
}
