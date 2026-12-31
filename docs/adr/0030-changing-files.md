# 30. Change files so that a cut connection does no harm

Accepted, 31 December 2026, as part of the Phase 5 plan.

## Context

SFTP can only write into a file piece by piece, and it has no undo. If the connection ends half-way, half a file could stay in the place of a working one, and the site would be down. Sites without SSH also have no WPKeep backup.

## Decision

A file is replaced in this order:

1. WPKeep compares it with the version that the user opened. If they differ, it stops with `FILE_CHANGED`.
2. It copies the old version to this computer.
3. It writes the new one next to it, under a random name that starts with `.wpkeep-`. Only the account can read that file. It keeps its ending, so that a web server never shows PHP code as text. In `mu-plugins` it ends in `.part`, because WordPress runs every PHP file there, also half of one.
4. It checks the size, and the content up to 1 MB. Then it copies the group and the rights of the old file. If the owner would change, or a group that matters, it stops.
5. It checks the old file and its folder again, and switches the two in one step with `posix-rename`.

- Until step 5 the user can cancel, and WPKeep removes everything again. Step 5 runs to its end.
- A server without `posix-rename` gets a slower way: the old file moves aside, the new one takes its place, and the old one goes. The place is empty for a moment.
- WPKeep notes each temporary name before it creates the file. The next change on that site removes what a cut connection left. If an old file was moved aside and its place is empty, it goes back.
- Nothing is overwritten without the user knowing: new files, new folders and moves stop if the name is taken.
- Deleting takes a link itself and never what it leads to. A folder is copied first and then removed from the inside out.
- Old versions stay for 30 days, encrypted with the site's key from the password store. Above 200 MB in one change WPKeep asks again and keeps none. They go when the site is removed from WPKeep.
- Logins as `root` only look and download.
- An upload or a download waits for a change that runs, and then holds nothing up. Everything else that changes a site still runs alone.

Each copy is a file in `old-files`: the text `WPKEEPO1`, then pieces of up to 256 KB. A piece has its length (4 bytes), a nonce (24 bytes) and the encrypted data (XChaCha20-Poly1305). Its first byte says whether it begins an entry, continues a file or ends the copy. The site, the copy's ID and the number of the piece are part of the proof, so a missing or moved piece is noticed.

## Alternatives

- Writing into the old file directly. It is simpler and keeps owner and rights, but a cut leaves half a file.
- Cleaning up as soon as WPKeep connects. The plan said so, but connecting never changes a site, and that is worth more than a small file with a random name.
- Keeping old versions on the server. They would use the site's space, and a visitor could reach them.
- One key for all old versions. Removing a site would then not make its old versions unreadable.

## Consequences

- Between the last check and the switch, someone else's change can still get lost for a fraction of a second. The old version that WPKeep kept doesn't have it.
- Access lists beyond the usual rights aren't copied.
- A login with another name that has root's rights is noticed only when it writes a file.
- WPKeep can't replace a file that the web server's own user owns. Some hosts create plugins' files that way.
- Moving the app's data to another computer makes old versions unreadable, like the saved logins.
