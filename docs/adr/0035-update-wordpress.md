# 35. Update WordPress itself

Accepted, 2 January 2027, as the first part of the automatic updates plan. The rules of ADR 18 and 19 apply here too.

## Context

WPKeep shows that a site has an old WordPress, but couldn't update it. This touches thousands of files and the database, and a site that stops halfway may not start any more.

## Decision

- The user picks sites and sees the old and the new version of each. WPKeep makes its usual backup first, and warns about a big release, such as from 7.0 to 7.1.
- Just before the update, WPKeep asks the site what WordPress.org offers. If either version is another one by now, nothing changes.
- One command on the server updates the files and then the database, so a lost connection can't come between the two. It is ended after 15 minutes, which is as long as WordPress keeps other updates out.
- Plugins and themes are left out. They have no part in this update, and a broken one could stop it.
- WordPress writes its version last. If the old version is still there, WPKeep says that nothing changed only for reasons that WordPress finds before it copies the first file. Otherwise it asks the user to check the site.
- Afterwards WPKeep compares the database's version too. If it is old, the result says so, although WordPress itself is new.

## Alternatives

- Two commands. Simpler, but a break between them leaves an old database without anyone noticing.
- Go back to the old version when something fails. The database may already have changed, and the old WordPress may not understand it.

## Consequences

- WPKeep can't undo this update. A backup of the usual kind has the database but not WordPress's own files.
- The reasons for a failure are recognized by their English text. A site in another language is shown as needing a check more often.
- A network of several sites is refused, as for plugins.
