import { type FormEvent, useState } from "react";

import {
  credentialDelete,
  credentialSet,
  profileRemove,
  profileTest,
  profileUpdate,
} from "./core";
import type { ProfileView } from "./generated/ProfileView";
import { useAction } from "./useAction";
import { kindName, profileState } from "./words";

/** One way to reach a site. */
export function ProfileRow({ profile, paused }: { profile: ProfileView; paused: boolean }) {
  const [editing, setEditing] = useState(false);
  const [secret, setSecret] = useState("");
  const { busy, error, run } = useAction();
  const name = kindName(profile.kind);

  async function saveSecret(event: FormEvent) {
    event.preventDefault();
    if (await run(() => credentialSet(profile.id, "password", secret))) setEditing(false);
    setSecret("");
  }

  return (
    <li>
      <div className="row">
        <div>
          <strong>{name}</strong>
          <p>{profileState(profile)}</p>
        </div>
        <div className="actions">
          <button
            aria-label={`Test ${name}`}
            disabled={busy || paused || !profile.enabled || !profile.has_credential}
            onClick={() => run(() => profileTest(profile.id))}
          >
            Test
          </button>
          <button className="plain" onClick={() => setEditing(!editing)}>
            {profile.has_credential ? "Change password" : "Add password"}
          </button>
          {profile.has_credential && (
            <button
              className="plain"
              disabled={busy}
              onClick={() => run(() => credentialDelete(profile.id))}
            >
              Delete password
            </button>
          )}
          <button
            className="plain"
            disabled={busy}
            onClick={() =>
              run(() => profileUpdate(profile.id, profile.settings, !profile.enabled))
            }
          >
            {profile.enabled ? "Turn off" : "Turn on"}
          </button>
          <button
            className="plain"
            aria-label={`Remove ${name}`}
            disabled={busy}
            onClick={() => run(() => profileRemove(profile.id))}
          >
            Remove
          </button>
        </div>
      </div>
      {editing && (
        <form className="row" onSubmit={saveSecret}>
          <label>
            Password for {name}
            <input
              type="password"
              required
              autoFocus
              autoComplete="off"
              value={secret}
              onChange={(event) => setSecret(event.target.value)}
            />
          </label>
          <button disabled={busy}>Save password</button>
        </form>
      )}
      {error && <p role="alert">{error}</p>}
    </li>
  );
}
