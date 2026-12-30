import { type FormEvent, useState } from "react";

import { Field } from "./Field";
import type { ProfileView } from "./generated/ProfileView";
import { ErrorNote } from "./Note";
import type { Login } from "./search";
import { useAction } from "./useAction";

type Settings = ProfileView["settings"];

interface Props {
  settings?: Settings;
  save: (settings: Settings) => Promise<unknown>;
  onClose: () => void;
  /** What a new connection starts with. */
  login?: Login;
}

const empty = { host: "", port: "22", user: "", path: "", wp_cli: "" };

const icons = {
  host: "server",
  port: undefined,
  user: "user",
  path: "folder",
  wp_cli: "plug",
} as const;

/** How to reach a server over SSH. The login itself is asked for separately. */
export function SshForm({ settings, save, onClose, login }: Props) {
  const [values, setValues] = useState({ ...empty, ...login, ...settings });
  const { busy, error, run } = useAction();

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (await run(() => save(values))) onClose();
  }

  const field = (name: keyof typeof empty, label: string, example: string, required = true) => (
    <Field label={label} icon={icons[name]}>
      <input
        required={required}
        autoComplete="off"
        autoCapitalize="none"
        spellCheck={false}
        placeholder={example}
        value={values[name]}
        onChange={(event) => setValues({ ...values, [name]: event.target.value })}
      />
    </Field>
  );

  return (
    <form className="notice" onSubmit={submit}>
      <h3 className="heading">{settings ? "Change SSH connection" : "Connect over SSH"}</h3>
      {field("host", "Server", "ssh.example.com")}
      {field("port", "Port", "22")}
      {field("user", "User name", "bakery")}
      {field("path", "WordPress folder on the server", "/home/bakery/public_html")}
      {field("wp_cli", "Location of WP-CLI, only if WPKeep can't find it", "/usr/local/bin/wp", false)}
      {error && <ErrorNote>{error}</ErrorNote>}
      <div className="actions">
        <button className="btn btn-primary" disabled={busy}>{settings ? "Save connection" : "Continue"}</button>
        <button type="button" className="btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}
