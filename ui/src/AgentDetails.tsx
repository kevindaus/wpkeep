import { useEffect, useState } from "react";

import { agentAbout, agentRemove, agentUpdate, errorMessage } from "./core";
import type { AgentRemovedView } from "./generated/AgentRemovedView";
import type { AgentView } from "./generated/AgentView";
import type { ProfileView } from "./generated/ProfileView";
import { ErrorNote } from "./Note";
import { useAction } from "./useAction";

/** What a working agent is, with its update if there is one. */
export function AgentDetails({ profile }: { profile: ProfileView }) {
  const [about, setAbout] = useState<AgentView>();
  const [problem, setProblem] = useState<string>();
  const { busy, error, run } = useAction();
  const { id } = profile;

  useEffect(() => {
    let current = true;
    agentAbout(id).then(
      (about) => current && setAbout(about),
      (error) => current && setProblem(errorMessage(error)),
    );
    return () => {
      current = false;
    };
  }, [id]);

  if (problem) return <ErrorNote>{problem}</ErrorNote>;
  if (!about) return <p className="meta">Asking the agent for its version…</p>;
  return (
    <>
      <dl className="facts">
        <dt>Version</dt>
        <dd>{about.version}</dd>
        <dt>Folder</dt>
        <dd>{about.folder}</dd>
      </dl>
      {about.update && (
        <div className="toolbar">
          <p>Version {about.update} of the agent is available.</p>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() =>
              run(async () => {
                await agentUpdate(id);
                setAbout(await agentAbout(id));
              })
            }
          >
            {busy ? "Updating…" : "Update the agent"}
          </button>
        </div>
      )}
      {error && <ErrorNote>{error}</ErrorNote>}
    </>
  );
}

interface RemoveProps {
  profile: ProfileView;
  onRemoved: (removed: AgentRemovedView) => void;
  onClose: () => void;
}

/** Asks first, and offers to forget an agent that can't be reached. */
export function RemoveAgent({ profile, onRemoved, onClose }: RemoveProps) {
  const { busy, error, run } = useAction();
  const remove = (anyway: boolean) =>
    run(async () => onRemoved(await agentRemove(profile.id, anyway)));

  return (
    <div className="notice" role="group" aria-label="Remove the agent">
      <p>
        Remove the agent from the site? It stops trusting this computer and deletes itself.
        WordPress and its content stay as they are.
      </p>
      {error && (
        <>
          <ErrorNote>{error}</ErrorNote>
          <p>
            You can also remove it only from WPKeep. Nobody can use the agent then, but its folder
            stays on the site until you delete it.
          </p>
        </>
      )}
      <div className="toolbar">
        <button className="btn btn-danger" disabled={busy} onClick={() => void remove(false)}>
          {busy ? "Removing…" : error ? "Try again" : "Remove the agent"}
        </button>
        {error && (
          <button className="btn btn-danger" disabled={busy} onClick={() => void remove(true)}>
            Remove it only from WPKeep
          </button>
        )}
        <button className="btn" disabled={busy} onClick={onClose}>
          Keep it
        </button>
      </div>
    </div>
  );
}
