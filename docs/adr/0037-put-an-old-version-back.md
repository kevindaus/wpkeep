# 37. Put an old plugin or theme back by itself

Accepted, 2 January 2027, as the third part of the automatic updates plan. It changes one rule of ADR 18: there, the user decides what to switch back, because someone is watching. During a run of updates, nobody may be.

## Context

A run of updates stops at the first one that breaks the site, and has made a backup just before. Restoring all of it would also take back the orders and comments that came in since.

## Decision

- If the site doesn't work after the update of a plugin or theme, or the update ended halfway, WPKeep puts the old files back from the run's own backup, without asking. Then it checks the site again and ends the run.
- It does this only in a run, which checked just before that the site worked. Updates that the user makes one at a time still stop and report.
- Only the files of that one plugin or theme change. The database stays, so what the update changed there stays too.
- This computer picks the files out of the backup and sends only those. They go into a folder of their own first. Then one script on the server moves the new version out and the old one in, which takes a moment and doesn't need the connection. If that fails, it puts the new version back.
- Nothing is used unless the whole backup file is intact. WPKeep refuses if the backup settings may have left out a part of the plugin, or if it is a link to another folder.
- WordPress itself is never put back. Its database may be new already.

## Alternatives

- Switch the plugin off. The site would start, but without its shop or its forms.
- Install the old version from WordPress.org. Paid plugins aren't there, and the files may have been changed.
- Send the whole backup and let the server pick. Simpler, but slow and it needs much space.

## Consequences

- A plugin that changed its tables in the update may not work with them in its old version. WPKeep checks only that WordPress starts and the home page opens.
- If the home page breaks for another reason at that very moment, WPKeep blames the update.
- Without backups before updates, or with only the database in them, nothing can be put back. WPKeep says so.
- Reading a big backup takes a while, and the site stays broken for that long.
- The update that was taken back shows up again when WordPress next asks for updates, which can take half a day.
