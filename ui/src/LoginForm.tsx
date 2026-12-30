import { type FormEvent, useState } from "react";

import { credentialImportKey, credentialSet, credentialSetUpKey } from "./core";
import { Field } from "./Field";
import type { ProfileView } from "./generated/ProfileView";
import { ErrorNote } from "./Note";
import { useAction } from "./useAction";
import { kindName } from "./words";

type Way = "newKey" | "password" | "keyFile";

const WAYS: Record<Way, { name: string; button: string; about?: string }> = {
  newKey: {
    name: "WPKeep's own key (recommended)",
    button: "Set up key",
    about:
      "WPKeep logs in with the password once, adds its key to ~/.ssh/authorized_keys on the server, and doesn't save the password. All servers you set up this way get the same key.",
  },
  password: { name: "Password, saved in WPKeep", button: "Save password" },
  keyFile: {
    name: "Private key file",
    button: "Choose key file…",
    about:
      "WPKeep keeps its own encrypted copy of the key. Your file doesn't change, and the passphrase isn't saved.",
  },
};

/** Asks for a password or a private key. Neither stays in the interface. */
export function LoginForm({
  profile,
  onSetUpKey,
  onClose,
}: {
  profile: ProfileView;
  onSetUpKey: () => void;
  onClose: () => void;
}) {
  const [way, setWay] = useState<Way>(profile.kind === "ssh" ? "newKey" : "password");
  const [secret, setSecret] = useState("");
  const { busy, error, run } = useAction();
  const { button, about } = WAYS[way];

  async function submit(event: FormEvent) {
    event.preventDefault();
    let saved = true;
    const done = await run(async () => {
      if (way === "keyFile") saved = await credentialImportKey(profile.id, secret);
      else if (way === "password") await credentialSet(profile.id, "password", secret);
      else {
        await credentialSetUpKey(profile.id, secret);
        onSetUpKey();
      }
    });
    if (done && saved) {
      setSecret("");
      onClose();
    } else if (way !== "keyFile") {
      setSecret("");
    }
  }

  return (
    <form className="notice" onSubmit={submit}>
      {profile.kind === "ssh" && (
        <fieldset className="grid gap-2">
          <legend className="field-label mb-2">Log in with</legend>
          {(Object.keys(WAYS) as Way[]).map((choice) => (
            <label className="choice" key={choice}>
              <input
                type="radio"
                className="check"
                name="login"
                checked={way === choice}
                onChange={() => {
                  setWay(choice);
                  setSecret("");
                }}
              />
              {WAYS[choice].name}
            </label>
          ))}
        </fieldset>
      )}
      <Field
        icon="lock"
        label={
          way === "keyFile"
            ? "Passphrase of the key, if it has one"
            : `Password for ${kindName(profile.kind)}`
        }
      >
        <input
          type="password"
          required={way !== "keyFile"}
          autoComplete="off"
          value={secret}
          onChange={(event) => setSecret(event.target.value)}
        />
      </Field>
      {about && <p className="text-ink-muted">{about}</p>}
      {error && <ErrorNote>{error}</ErrorNote>}
      <button className="btn btn-primary" disabled={busy}>{button}</button>
    </form>
  );
}
