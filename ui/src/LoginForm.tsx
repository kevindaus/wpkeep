import { type FormEvent, useState } from "react";

import { credentialImportKey, credentialSet } from "./core";
import type { ProfileView } from "./generated/ProfileView";
import { useAction } from "./useAction";
import { kindName } from "./words";

/** Asks for a password or a private key. Neither stays in the interface. */
export function LoginForm({ profile, onClose }: { profile: ProfileView; onClose: () => void }) {
  const [useKey, setUseKey] = useState(false);
  const [secret, setSecret] = useState("");
  const { busy, error, run } = useAction();

  async function submit(event: FormEvent) {
    event.preventDefault();
    let saved = true;
    const done = await run(async () => {
      if (useKey) saved = await credentialImportKey(profile.id, secret);
      else await credentialSet(profile.id, "password", secret);
    });
    if (done && saved) {
      setSecret("");
      onClose();
    } else if (!useKey) {
      setSecret("");
    }
  }

  const choose = (key: boolean) => {
    setUseKey(key);
    setSecret("");
  };

  return (
    <form className="login" onSubmit={submit}>
      {profile.kind === "ssh" && (
        <fieldset>
          <legend>Log in with</legend>
          <label className="choice">
            <input type="radio" name="login" checked={!useKey} onChange={() => choose(false)} />
            Password
          </label>
          <label className="choice">
            <input type="radio" name="login" checked={useKey} onChange={() => choose(true)} />
            Private key file
          </label>
        </fieldset>
      )}
      <label>
        {useKey ? "Passphrase of the key, if it has one" : `Password for ${kindName(profile.kind)}`}
        <input
          type="password"
          required={!useKey}
          autoComplete="off"
          value={secret}
          onChange={(event) => setSecret(event.target.value)}
        />
      </label>
      {useKey && (
        <p>
          WPKeep keeps its own encrypted copy of the key. Your file doesn't change, and the
          passphrase isn't saved.
        </p>
      )}
      {error && <p role="alert">{error}</p>}
      <button disabled={busy}>{useKey ? "Choose key file…" : "Save password"}</button>
    </form>
  );
}
