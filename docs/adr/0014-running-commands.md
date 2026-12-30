# 14. Run fixed commands, never as root on a site's code

Accepted, 29 December 2026.

## Context

SSH sends a command as one line of text, which the server's shell interprets. A folder name with a quote in it could become a second command. WP-CLI also loads the site's own PHP code, so whoever can change the site decides what runs.

## Decision

- Programs and options come from WPKeep's source code. Values are added one by one, and a single function quotes every word. No other part of WPKeep can pass command text.
- The first command on a connection checks that the shell leaves quoted text alone. If it doesn't, nothing else runs.
- With a root login, WPKeep looks up who owns the site's files and runs the site's code as that account, through `runuser`. If root owns them, or the owners of the folder and of `wp-load.php` disagree, it refuses. `wp-load.php` may differ if the folder belongs to root.
- A small fixed script on the server stops the command when its input ends. That covers cancelling, a time limit and a lost connection.
- WP-CLI starts in the site's folder, because some hosts, such as RunCloud, load a part of `wp-config.php` from there by name alone. WP-CLI also runs PHP that a `wp-cli.yml` in the current folder, or any folder above, names. If there is one, WP-CLI starts in `/` instead.
- Output is limited to 4 MB, and error text is cut at 64 KB. Neither is logged or shown. At most four commands run at once per connection.

## Alternatives

- The stop signal of SSH. OpenSSH ignores it for root logins, and a lost connection sends none. A trial left commands running.
- `sudo`, which needs setup on each server and can ask for a password.
- WP-CLI's `--allow-root`, which gives every plugin full control of the server.

## Consequences

- The server needs a POSIX `sh`. Switching from root needs Linux with `runuser` and GNU `stat`.
- A site that has a `wp-cli.yml` and also loads settings by name alone can't start. WPKeep then says that a file is missing.
- Switched commands get no home folder, so settings in the owner's `~/.wp-cli` don't apply.
