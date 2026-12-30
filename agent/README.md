# WPKeep Agent

A small PHP program that lets the WPKeep app read a WordPress site that has no SSH. It never changes a site. The app adds it with **Add WPKeep agent** on a site's page. It works in tests, and nobody has used it on a real site yet.

It needs PHP 7.4, WordPress 6.0 or newer, and HTTPS. It checks signatures with PHP's sodium library, or with the copy that comes with WordPress.

## Rules

- Every request is signed by the app, works once, and is at most two minutes old. Everything else gets an empty 401, before WordPress starts.
- A request picks an operation from the fixed list in `src/Operations.php`. It can't bring code, commands, paths to load or addresses.
- Without valid settings, everything is refused. An agent that nobody pairs within a day switches itself off.
- It works for the site that the user agreed to. After a change of address or database it only says who it is.
- Private files start with a line that stops PHP. The agent reads them as text and never runs them.
- An error's text stays on the server, because it can hold passwords. The app gets a reason from a fixed list.
- The only code that the agent writes is its own newer version, and only if its maker signed it. [Agent releases](../docs/agent-releases.md) says how.
- The agent calls only the functions listed in `tests/forbidden.php`. Adding one there is a security decision.

[ADR 23](../docs/adr/0023-agent-requests.md) has the reasons. [ADR 24](../docs/adr/0024-reading-through-the-agent.md) says how it starts WordPress, and [ADR 25](../docs/adr/0025-installing-the-agent.md) how it is installed, paired and removed. [ADR 26](../docs/adr/0026-agent-updates.md) covers updates and new keys, and [ADR 27](../docs/adr/0027-agent-in-the-app.md) how the app uses it.

## Files on a site

| File | Holds |
|---|---|
| `agent.php` | Picks the version to run. No update changes it |
| `src/` | The code, the same on every site |
| `incoming/`, `previous/` | Only during an update: the new version while it is tried, and the old one |
| `config.php` | The agent's ID, the app's public key, which operations are allowed, and when it was made |
| `keys.php` | The key that the agent signs its answers with, and the site it was paired with |
| `rate.php`, `agent-log.php`, `nonces/` | The request limit, a log, and requests seen in the last five minutes |
| `update.php` | Only during an update: the signed list of its files |
| `revoked.php` | Only there if the agent was removed and couldn't delete itself. It refuses everything |

From `keys.php` on, they are in `<agent folder>-private` beside the website's folder, or in `state/` where the host doesn't allow that.

## Tests

`tests/vectors.json` holds signatures that a third library made. The PHP and the Rust side must both agree with them.

`crates/wpkeep-agent/tests/server/run.sh` tests everything on real web servers and real WordPress sites, with Docker. It compares each list with WP-CLI's.
