import { type FormEvent, useState } from "react";

import type { ProfileView } from "./generated/ProfileView";
import { useAction } from "./useAction";

type Settings = ProfileView["settings"];

interface Props {
  settings?: Settings;
  save: (settings: Settings) => Promise<unknown>;
  onClose: () => void;
}

const empty = { host: "", port: "22", user: "", path: "", wp_cli: "" };

/** How to reach a server over SSH. The login itself is asked for separately. */
export function SshForm({ settings, save, onClose }: Props) {
  const [values, setValues] = useState({ ...empty, ...settings });
  const { busy, error, run } = useAction();

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (await run(() => save(values))) onClose();
  }

  const field = (name: keyof typeof empty, label: string, example: string, required = true) => (
    <label>
      {label}
      <input
        required={required}
        autoComplete="off"
        autoCapitalize="none"
        spellCheck={false}
        placeholder={example}
        value={values[name]}
        onChange={(event) => setValues({ ...values, [name]: event.target.value })}
      />
    </label>
  );

  return (
    <form className="notice" onSubmit={submit}>
      <h3>{settings ? "Change SSH connection" : "Connect over SSH"}</h3>
      {field("host", "Server", "ssh.example.com")}
      {field("port", "Port", "22")}
      {field("user", "User name", "bakery")}
      {field("path", "WordPress folder on the server", "/home/bakery/public_html")}
      {field("wp_cli", "Location of WP-CLI, only if WPKeep can't find it", "/usr/local/bin/wp", false)}
      {error && <p role="alert">{error}</p>}
      <div className="actions">
        <button disabled={busy}>{settings ? "Save connection" : "Continue"}</button>
        <button type="button" className="plain" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}
