import { type FormEvent, useState } from "react";

import { vaultUnlock } from "./core";
import { Field } from "./Field";
import type { VaultView } from "./generated/VaultView";
import { ErrorNote } from "./Note";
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
    <form className="notice m-4" onSubmit={submit}>
      <h2 className="heading">{choosing ? "Choose a passphrase" : "Unlock your credentials"}</h2>
      {choosing && (
        <p>
          This computer has no password store, so a passphrase protects your credentials. WPKeep
          asks for it each time it starts, and it can't be recovered.
        </p>
      )}
      {!asks && <p>{vaultProblems[vault]}</p>}
      {asks && (
        <Field label="Passphrase" icon="lock">
          <input
            type="password"
            required
            minLength={choosing ? 12 : undefined}
            autoComplete="off"
            value={passphrase}
            onChange={(event) => setPassphrase(event.target.value)}
          />
        </Field>
      )}
      {choosing && (
        <Field label="Repeat the passphrase" icon="lock">
          <input
            type="password"
            required
            autoComplete="off"
            value={repeated}
            onChange={(event) => setRepeated(event.target.value)}
          />
        </Field>
      )}
      {differs && <ErrorNote>The two passphrases differ.</ErrorNote>}
      {error && <ErrorNote>{error}</ErrorNote>}
      <button className="btn btn-primary" disabled={busy || (choosing && repeated !== passphrase)}>
        {asks ? (choosing ? "Save passphrase" : "Unlock") : "Try again"}
      </button>
    </form>
  );
}
