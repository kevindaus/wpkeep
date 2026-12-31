import { type FormEvent, useState } from "react";

import { agentCheck, agentConfirm, agentInstall, agentSaveZip } from "./core";
import { Field } from "./Field";
import type { AgentSiteView } from "./generated/AgentSiteView";
import type { ProfileView } from "./generated/ProfileView";
import type { SiteView } from "./generated/SiteView";
import { ErrorNote, Warning } from "./Note";
import { useAction } from "./useAction";
import { sameAddress } from "./words";

interface FormProps {
  site: SiteView;
  /** WPKeep can put it there by itself. */
  canUpload: boolean;
  onClose: () => void;
}

/** Makes a new agent for a site. Pairing it comes after that. */
export function AgentForm({ site, canUpload, onClose }: FormProps) {
  const [address, setAddress] = useState(site.url);
  const { busy, error, run } = useAction();

  async function submit(event: FormEvent) {
    event.preventDefault();
    const byHand = (event.nativeEvent as SubmitEvent).submitter?.dataset.way === "zip";
    let isMade = true;
    const worked = await run(async () => {
      if (byHand || !canUpload) isMade = await agentSaveZip(site.id, address);
      else await agentInstall(site.id, address);
    });
    if (worked && isMade) onClose();
  }

  return (
    <form className="notice" onSubmit={submit}>
      <h3 className="heading">Add the WPKeep agent</h3>
      <p>
        The agent is a small program in the site's WordPress folder. It lets WPKeep read the site
        over HTTPS, without SSH. It can't change the site, and it answers only this computer.
      </p>
      <Field label="Address of the folder with WordPress" icon="folder">
        <input
          required
          type="url"
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          placeholder="https://example.com"
          value={address}
          onChange={(event) => setAddress(event.target.value)}
        />
      </Field>
      <p className="meta">
        This is usually the address of the site. If the file wp-load.php is in a folder below it,
        add that folder, such as https://example.com/wp.
      </p>
      {error && <ErrorNote>{error}</ErrorNote>}
      <div className="toolbar">
        {canUpload && (
          <button className="btn btn-primary" disabled={busy}>
            {busy ? "Working…" : "Let WPKeep put it there"}
          </button>
        )}
        <button className={canUpload ? "btn" : "btn btn-primary"} data-way="zip" disabled={busy}>
          Save a ZIP file to upload
        </button>
        <button type="button" className="btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}

interface PairingProps {
  profile: ProfileView;
  site: SiteView;
  /** Makes another agent, because this one can't be used. */
  onStartAgain: () => void;
}

/** Finds out which site a new agent is on, and asks whether it is the right one. */
export function AgentPairing({ profile, site, onStartAgain }: PairingProps) {
  const [found, setFound] = useState<AgentSiteView>();
  const { busy, error, run } = useAction();
  const known = found && (found.instead_of ?? site.url);

  if (found) {
    return (
      <section className="notice" aria-label="Pair the agent">
        <h3 className="heading">Is this the right site?</h3>
        <dl className="facts">
          <dt>Name</dt>
          <dd>{found.name || "Not given"}</dd>
          <dt>Address</dt>
          <dd>{found.address}</dd>
          <dt>WordPress</dt>
          <dd>{found.wordpress_version}</dd>
          <dt>PHP</dt>
          <dd>{found.php_version}</dd>
        </dl>
        {found.instead_of !== null ? (
          <Warning>
            {sameAddress(found.instead_of, found.address)
              ? "The address is the one WPKeep knows, but the site uses another database. That can happen after a move, or on a copy of the site."
              : `WPKeep knows this site as ${found.instead_of}. The agent may be on another site.`}
          </Warning>
        ) : (
          known &&
          !sameAddress(known, found.address) && (
            <Warning>You entered {known} for this site. The agent may be on another site.</Warning>
          )
        )}
        {error && <ErrorNote>{error}</ErrorNote>}
        <div className="toolbar">
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => run(() => agentConfirm(profile.id))}
          >
            {busy ? "Pairing…" : "Yes, pair it"}
          </button>
          <button className="btn" disabled={busy} onClick={() => setFound(undefined)}>
            No
          </button>
        </div>
      </section>
    );
  }

  return (
    <section className="notice" aria-label="Pair the agent">
      <h3 className="heading">Finish adding the agent</h3>
      <p>If WPKeep put the agent on the site itself, choose Check. Otherwise:</p>
      <ol className="grid list-decimal gap-1 pl-5">
        <li>Open your host's file manager, or connect with an SFTP program.</li>
        <li>Upload wpkeep-agent.zip to the folder that holds wp-load.php.</li>
        <li>
          Extract it there. A folder whose name starts with wpkeep-agent- appears next to
          wp-load.php. Without an extract button, extract the file on this computer and upload that
          folder.
        </li>
        <li>Delete wpkeep-agent.zip from the site.</li>
        <li>Choose Check. A new agent waits one day, and then a new one is needed.</li>
      </ol>
      {error && <ErrorNote>{error}</ErrorNote>}
      <div className="toolbar">
        <button
          className="btn btn-primary"
          disabled={busy}
          onClick={() => run(async () => setFound(await agentCheck(profile.id)))}
        >
          {busy ? "Checking…" : "Check"}
        </button>
        <button className="btn" disabled={busy} onClick={onStartAgain}>
          Make a new agent
        </button>
      </div>
    </section>
  );
}
