# 34. Look for WordPress and WP-CLI with one fixed script

Accepted, 2 January 2027, at Kevin's request.

## Context

Over SSH, people had to type the site's folder, and often also where WP-CLI is. Few know either by heart. Over SFTP, WPKeep already looks for the folder.

## Decision

- Right after the login, WPKeep runs one script, `crates/wpkeep-ssh/src/find.sh`, for whatever the connection's settings leave empty. What the user entered is used as it is. If both are entered, the script doesn't run.
- The script is part of WPKeep's source code and gets no text from outside. It changes nothing, leaves no file on the server, and starts neither WordPress nor WP-CLI.
- It is written for any POSIX shell, because not every server has bash.
- WP-CLI is looked for like `which wp` does, then in the usual places, and last with a normal login shell, whose settings can name more folders. It is looked up on every connection and not saved, because an update of the server can move it.
- WordPress is looked for in sub folders: up to five below the home folder and below the usual folders for websites, such as `/var/www`. Root also looks below `/home`. Links in the home folder are followed, others aren't. Hidden folders and the inside of a WordPress site's own folders are left out. A folder counts if it has `wp-load.php`, WordPress's version file and a `wp-config.php`, which may be one folder up.
- If the account has exactly one site of its own, WPKeep uses it, and saves the folder once the connection works. Otherwise the user chooses.
- A site is the account's own if it is below the home folder or if the account owns its `wp-load.php`. WP-CLI runs the code of the site, so one that belongs to someone else is never used without asking.
- The search for sites gets twelve seconds. If that isn't enough, the user chooses from what was found.

## Alternatives

- `which wp` alone. A command over SSH doesn't read the files that set up a normal login, so it can miss WP-CLI. Some servers have no `which`.
- `wp find` of WP-CLI, an extra package that few servers have.
- Asking each site for its address, to pick the right one of several. That starts the code of every site on the server.
- SFTP's search, which needs a request for each folder and can't find WP-CLI.

## Consequences

- The login shell runs the account's own login files, as a normal login does.
- Where the server has no `timeout` command, a very slow search ends with the connection's own time limit.
- A login that sees several sites still needs one click for each site.
