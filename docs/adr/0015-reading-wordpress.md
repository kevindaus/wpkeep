# 15. Read WordPress through WP-CLI and trust none of its output

Accepted, 29 December 2026.

## Context

WP-CLI knows WordPress well, but login files and must-use plugins can print into its output, even with plugins skipped. Its errors are only text.

## Decision

- WPKeep supports WP-CLI 2.10 and newer, and checks the version once per connection.
- It searches the output for JSON of the expected shape and ignores everything else. Every field is then checked like any other answer from a site.
- It recognizes common failures by their English text. The text itself is never logged or shown. An unknown failure is reported with its exit code only.
- When PHP stops, WPKeep explains why in its own words. From the output it takes only the name of a missing function and the site's file and line, and only if they hold nothing but usual characters. PHP writes the arguments of functions into its errors, and those can be passwords.
- `system.info` says whether its PHP version belongs to the website or the command line, because a server can use two.
- The plugin list leaves out must-use plugins and drop-ins, because they can't be switched or updated.
- `sha2`, which russh already brings in, hashes the database settings for the site's identity.

## Alternatives

- A small PHP script sent through WP-CLI's `eval`, which the project rules out.
- Reading version files directly, which can't tell which plugins are active.

## Consequences

- WordPress translates some of its errors. On such a site, a database that is down can show up as a general WP-CLI failure.
- Available updates come from WordPress's own last check and can be some hours old.
- `crates/wpkeep-ssh/tests/server/run.sh` runs the adapter tests against two servers in containers.
