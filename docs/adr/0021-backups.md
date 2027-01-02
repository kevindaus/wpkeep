# 21. Copy sites over SSH into encrypted files on this computer

Accepted, 30 December 2026, as part of the backup plan.

## Context

An update that goes wrong can't be undone without a backup. A backup holds everything private about a site, so it must not lie around readable. It also must not slow the site down or fill the server's disk, and half a copy must never look like a backup.

## Decision

**Copying**

- WP-CLI exports the database and `tar` packs the files. Both write straight into the SSH connection, so nothing is left on the server. Both run at low priority and as the owner of the site's files. One backup runs at a time for each server.
- Compression happens on this computer, which costs the server less.
- A folder that WordPress names and that is a link to another place, such as the uploads, is copied on its own. Other links are kept as links and listed in the history and in the ZIP file, because what they lead to isn't copied.
- The dump is cut out of whatever else the site prints, and must end with its own closing line. `tar` may report files that changed during the copy. Any other problem, such as a file it can't read, fails the backup.
- While a site is backed up, WPKeep refuses other changes to it.

**The file**

- A file starts with `WPKEEPB1`, the id of the recovery code (8 bytes), and the file's own random key, encrypted with the key from the recovery code (24 bytes nonce, 48 bytes text).
- Then come pieces: the length (4 bytes, little endian), a nonce (24 bytes) and up to 1 MB, compressed with gzip and encrypted with XChaCha20-Poly1305. Each piece is bound to its number and to whether it is the last, so a piece that is changed, moved, missing or added is noticed.
- WPKeep then reads the whole file again from the disk. Only after that does the history call it complete. A failed or cancelled copy is removed, and its reason stays in the history.
- The history in WPKeep's database holds no secret and nothing from inside the site except versions and counts.

**The key**

- One recovery code opens all backups: 128 random bits and 12 bits that catch typing mistakes, as 28 letters and digits. WPKeep stores it like every other secret (ADR 7) and asks the user to save it before the first backup. It is the only secret that WPKeep shows.
- A backup can be saved as a normal ZIP file, which isn't encrypted. WPKeep says so first.

**Settings and schedule**

- One set of settings is for all sites, and a site can have its own. They say what to copy, what to leave out, when, how many stay, and in which folder.
- The user always chooses the folder in the system's own window, so the interface never passes a path. A chosen folder that is gone, such as one on a disk that isn't connected, fails the backup. WPKeep doesn't create it again.
- The schedule uses this computer's time and runs while WPKeep is open. A missed backup starts at the next start. After a failure, WPKeep tries again after 30 minutes, three times in all. A new schedule begins with its next time.
- At most three scheduled backups run at once, on different servers. This is an exception to ADR 17, as are automatic updates (ADR 38): they log in without the user opening the site. Connections that they opened are closed again.
- Old backups are deleted only after a new one is complete and checked. Those that the user keeps forever, those whose disk is away and the newest of each kind always stay.

**Before updates**

- Unless the user turns it off, WPKeep backs up each site just before it updates a plugin or theme there. If the backup isn't complete and checked, that site isn't updated. The other sites go on.
- **Stop** cancels the backups that run and starts no further update. An update that already began still finishes.
- The interface puts the two together. The core's update itself doesn't ask for a backup, because the user can turn it off.

**Restoring**

- A restore starts only after the user typed the site's name. WPKeep then reads the whole backup again, and makes a fresh one that covers exactly what will be replaced. Without a complete fresh backup, nothing is restored.
- Everything is first sent into folders of its own, called `.wpkeep-restore-` and a random name, inside the folders that will be replaced. Only the site's owner can open them. Up to here the site hasn't changed, and the user can cancel.
- Then one script does the rest on the server: it shows WordPress's maintenance page, sets the present database aside, loads the one from the backup, and moves the old files out and the new ones in. It needs no connection, so a break can't leave the site half restored. If a step fails, it puts the database and the files from before back.
- What the backup left out stays as it is. So do `wp-config.php`, because the password of the database may be another one by now, and the links to folders that are copied on their own. Tables that were added after the backup stay too. Other files that aren't in the backup are gone afterwards.
- At the end WPKeep starts WordPress with its plugins and theme, and says if that fails.
- WPKeep refuses networks of sites, sites that moved their folders since the backup, and sites with a folder on a disk of its own, because such a folder can't be swapped in one step.

## Alternatives

- Load the backup straight into the site. It needs less space, but a connection that breaks leaves half a site.
- Unpack over what is there. Files that were added since, such as those of an intruder, would stay.

- Encrypt with the vault's key alone. A broken computer would then take every backup with it.
- A password chosen by the user. It can be guessed offline, and it is asked for again and again.
- Write an archive on the server and download it. It needs free space there and can be left behind in a public folder.
- A schedule in the operating system. It would run without WPKeep, but needs a second program that can open the password store.
- `rsync` with small steps. It saves traffic but keeps files readable here and isn't on every host. It can come later.

## Consequences

- Backups need SSH and WP-CLI. Sites connected in another way have none yet.
- Each backup is a full copy, so it takes time and space. WPKeep stops before less than 512 MB is free on this computer.
- Each update makes its own full copy, also when several plugins are updated one after the other. These count towards how many stay.
- Tables that don't support transactions (MyISAM) can change while they are copied. Files and database are also not from exactly the same moment.
- If a database serves several sites, all of its tables are copied.
- Whoever has the recovery code and the files can read every backup. Whoever loses both the password store and the code can read none.
- Removing a site from WPKeep keeps its backup files.
- A restore needs room on the server for the backup, the site and a copy of its database at the same time.
- WordPress must still start without its plugins and theme, because WPKeep asks it where its folders are. A site whose core files, must-use plugins or database settings are broken has to be repaired first, or restored by hand from the ZIP file.
- If the server itself restarts while the script runs, nothing undoes the restore. The database and files from before are then in the restore's folder, and WPKeep never deletes that one.
- A backup is restored to its own site only, not to another one.
