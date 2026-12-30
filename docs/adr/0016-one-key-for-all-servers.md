# 16. Replace passwords with one WPKeep key for all servers

Accepted, 30 December 2026.

## Context

A saved password is worth more to a thief than a key, because it often opens other things too. `ssh-copy-id` solves this by hand. WPKeep can do it during the first login.

## Decision

- WPKeep makes one Ed25519 key, the first time it is needed. It is encrypted in the database, with an entry of its own in the vault. Every site that uses it gets an encrypted copy as its credential, so the adapter still can't reach another site's login.
- The user types the password once. It stays in memory while the user checks the server's fingerprint, and is forgotten after the key works, after a refused login, when the connection changes, and when WPKeep closes. It is never stored.
- WPKeep logs in with the password, adds one line to `~/.ssh/authorized_keys`, and logs in again with the key. Only then does it save the key for the site. A password that was saved before is replaced at that moment.
- The line is only ever added. Other lines and the rights of existing files stay as they are. If the key is already there, nothing changes.
- The line forbids port forwarding, agent forwarding, X11 forwarding and terminals, because WPKeep needs none of them.
- Saving the password and choosing a key file remain possible.

## Alternatives

- A separate key for each site. One leaked key would open one site only, and access could be withdrawn per site. This was recommended. The product owner chose one key, because it is simpler to recognize.
- Changing the server's settings to refuse passwords. That could lock people out, and needs rights that most accounts don't have.

## Consequences

- Whoever gets the key can log in to every server that was set up this way. The vault protects it.
- This is the first thing WPKeep writes to a server over SSH.
- Deleting the login or the site in WPKeep doesn't remove the line from the server. It ends in `WPKeep`, and the user can delete it.
- If the vault loses the key, WPKeep makes a new one for later servers. Replacing the key everywhere isn't built yet.
- Servers that keep keys elsewhere, or allow only passwords, can't use this. WPKeep then says so, and the added line may stay behind.
