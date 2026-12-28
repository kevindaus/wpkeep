import { type FormEvent, useState } from "react";

import { vaultUnlock } from "./core";
import type { VaultView } from "./generated/VaultView";
import { useAction } from "./useAction";
import { vaultProblems } from "./words";

/** Shown whenever credentials can't be used. */
export function VaultGate({ vault, onChange }: { vault: VaultView; onChange: () => void }) {
  const [passphrase, setPassphrase] = useState("");
  const [repeated, setRepeated] = useState("");
  const { busy, error, run } = useAction();
  if (vault === "ready") return null;

  const choosing = vault === "choose_passphrase";
  const asks = choosing || vault === "enter_passphrase";
  const differs = choosing && repeated !== "" && repeated !== passphrase;

  async function submit(event: FormEvent) {
    event.preventDefault();
    const done = await run(() => vaultUnlock(passphrase));
    if (done) {
      setPassphrase("");
      setRepeated("");
    }
    onChange();
  }

  return (
    <form className="notice" onSubmit={submit}>
      <h2>{choosing ? "Choose a passphrase" : "Unlock your credentials"}</h2>
      {choosing && (
        <p>
          This computer has no password store, so a passphrase protects your credentials. WPKeep
          asks for it each time it starts, and it can't be recovered.
        </p>
      )}
      {!asks && <p>{vaultProblems[vault]}</p>}
      {asks && (
        <label>
          Passphrase
          <input
            type="password"
            required
            minLength={choosing ? 12 : undefined}
            autoComplete="off"
            value={passphrase}
            onChange={(event) => setPassphrase(event.target.value)}
          />
        </label>
      )}
      {choosing && (
        <label>
          Repeat the passphrase
          <input
            type="password"
            required
            autoComplete="off"
            value={repeated}
            onChange={(event) => setRepeated(event.target.value)}
          />
        </label>
      )}
      {differs && <p role="alert">The two passphrases differ.</p>}
      {error && <p role="alert">{error}</p>}
      <button disabled={busy || (choosing && repeated !== passphrase)}>
        {asks ? (choosing ? "Save passphrase" : "Unlock") : "Try again"}
      </button>
    </form>
  );
}
