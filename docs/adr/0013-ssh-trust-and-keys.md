# 13. Confirm every new server, and copy keys into the vault

Accepted, 29 December 2026.

## Context

SSH only protects a login if the server is the right one. WPKeep also reconnects without the user, so it needs the key at any time.

## Decision

- An unknown or changed host key stops the connection before any login is sent. The user accepts the fingerprint that was shown, and only that one. Sites on the same host and port share it.
- WPKeep asks a known server for the kind of key it knows. If the server no longer has that kind, it counts as a change.
- If a different WordPress site answers than before, nothing runs on it until the user has seen both addresses and accepts the new one.
- The core opens the file window and reads the key, through Tauri's dialog plugin. The interface never sees the file, its name or its content.
- A chosen private key is copied into WPKeep's encrypted storage. Its passphrase unlocks it once and is not kept.
- WPKeep makes one login attempt per connection. If the server hangs up during login, that counts as a refusal and is not retried.

## Alternatives

- Trusting the first key silently, which never notices an attacker who is present at that moment.
- Keeping only the location of the key file and asking for the passphrase at each start, which stops unattended reconnecting.

## Consequences

- The copy no longer has its passphrase, so it depends on the vault. The original file does not change.
- Adding a site takes one more step.
