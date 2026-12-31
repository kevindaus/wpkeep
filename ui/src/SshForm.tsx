import { type FormEvent, useState } from "react";

import { Field } from "./Field";
import type { ProfileView } from "./generated/ProfileView";
import { ErrorNote } from "./Note";
import type { Login } from "./search";
import { useAction } from "./useAction";
import { kindName } from "./words";

type Settings = ProfileView["settings"];

interface Props {
  kind: "ssh" | "sftp";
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

/** How to reach a server over SSH or SFTP. The login itself is asked for separately. */
export function SshForm({ kind, settings, save, onClose, login }: Props) {
  const [values, setValues] = useState({ ...empty, ...login, ...settings });
  const { busy, error, run } = useAction();
  const isSftp = kind === "sftp";
  const name = kindName(kind);

  async function submit(event: FormEvent) {
    event.preventDefault();
    const { wp_cli, ...others } = values;
    if (await run(() => save(isSftp ? others : { ...others, wp_cli }))) onClose();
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
      <h3 className="heading">{settings ? `Change ${name} connection` : `Connect over ${name}`}</h3>
      {field("host", "Server", `${kind}.example.com`)}
      {field("port", "Port", "22")}
      {field("user", "User name", "bakery")}
      {field(
        "path",
        isSftp ? "WordPress folder, if you know it" : "WordPress folder on the server",
        "/home/bakery/public_html",
        !isSftp,
      )}
      {!isSftp &&
        field(
          "wp_cli",
          "Location of WP-CLI, only if WPKeep can't find it",
          "/usr/local/bin/wp",
          false,
        )}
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
