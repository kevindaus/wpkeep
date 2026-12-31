# 32. The file manager

Accepted, 31 December 2026, as part of the Phase 5 plan.

## Context

The interface shows text that websites chose, so WPKeep treats it as the part that could be taken over. It must not be able to send any file of this computer to a server. Users also expect to drop files on the window, and the system tells the window the paths of those.

## Decision

- The core asks for files in its own dialog, and also takes dropped ones. It keeps the paths and gives the interface a random name for each. An upload needs such a name, so only files that the user chose can leave this computer. A name works until its upload is complete or the interface forgets it.
- Downloads ask for a place in the core's own dialog, one by one. Nothing opens by itself.
- The interface keeps the queue and starts two transfers of a site at a time. SFTP allows no more than that either. Closing the site's tab doesn't stop what runs.
- The core sends progress a few times a second, not for every piece.
- WPKeep asks before it deletes, before it replaces a file, and before any change of a live site. If a file with the same name appears meanwhile, the upload stops and the user can replace it with one click.
- The folder is read again after every change, also after one that failed, because a part of it may have happened.
- Files that can hold passwords aren't downloaded. The copy would stay on this computer unencrypted.
- Only files are uploaded, not folders.

## Alternatives

- Passing paths through the interface, as Tauri's examples do. Then whoever controls the interface can read this computer's files.
- A queue in the core. It would survive a closed tab, but needs a second place that knows what the user agreed to.
- Showing the files at once when a site opens. Most visits don't need them, and each folder costs questions to the server.

## Consequences

- After a tab is closed, its running transfers can't be watched or cancelled any more.
- Uploading a folder means making it first and then choosing its files.
