# WPKeep Agent

A small PHP program that lets the WPKeep app read a WordPress site that has no SSH. It isn't finished: it can read a site, and the app can't install it yet. It never changes a site.

It needs PHP 7.4, WordPress 6.0 or newer, and HTTPS. It checks signatures with PHP's sodium library, or with the copy that comes with WordPress.

## Rules

- Every request is signed by the app, works once, and is at most two minutes old. Everything else gets an empty 401, before WordPress starts.
- A request picks an operation from the fixed list in `src/Operations.php`. It can't bring code, commands, paths to load or addresses.
- Without valid settings and keys, everything is refused.
- Private files start with a line that stops PHP. The agent reads them as text and never runs them.
- An error's text stays on the server, because it can hold passwords. The app gets a reason from a fixed list.
- The agent calls only the functions listed in `tests/forbidden.php`. Adding one there is a security decision.

[ADR 23](../docs/adr/0023-agent-requests.md) has the reasons. [ADR 24](../docs/adr/0024-reading-through-the-agent.md) says how it starts WordPress.

## Files on a site

| File | Holds |
|---|---|
| `agent.php`, `src/` | The code, the same on every site |
| `config.php` | The agent's ID, the app's public key, and which operations are allowed |
| `state/keys.php` | The key that the agent signs its answers with |
| `state/` | Requests seen in the last five minutes, the request limit, and a log |

## Tests

`tests/vectors.json` holds signatures that a third library made. The PHP and the Rust side must both agree with them.

`crates/wpkeep-agent/tests/server/run.sh` tests everything on real web servers and real WordPress sites, with Docker. It compares each list with WP-CLI's.
