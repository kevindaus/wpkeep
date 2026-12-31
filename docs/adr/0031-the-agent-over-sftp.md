# 31. Put the agent on a site over SFTP

Accepted, 31 December 2026, as part of the Phase 5 plan.

## Context

Many hosts give only SFTP. There, the agent is the only way for WPKeep to read versions, plugins and themes, and until now the user had to upload it by hand. SFTP runs no command, so WPKeep has to do each step itself, and the connection can end between any two of them.

## Decision

- SFTP does the same as SSH: it makes the folder, refuses one that is there, uploads the files, compares the hash of each one, and deletes them if anything went wrong.
- The settings of the agent are the last file to arrive and the first to go. Without them the agent does nothing, so a cut connection never leaves one that works.
- WPKeep uses SSH if the site has it, and SFTP if there is no SSH or it doesn't connect.
- WPKeep stays in the site's own folder here too. The agent may keep its key in a folder beside the website. If the agent is reached, it deletes that folder itself. If not, WPKeep deletes the agent's files and names the folder that may be left. Without the agent's files, nobody can use what is in it.
- Root only looks, as with other files. WPKeep offers the ZIP file instead.
- The files are readable by everyone and writable by the account, whatever the server's defaults are. PHP can run as another user, and nothing in the files is secret.
- The agent's files aren't kept as old versions. WPKeep makes a new agent when one is needed.

## Alternatives

- Deleting the folder beside the website too, because its name is known. It would be the one exception to a rule that users can rely on.
- Uploading a ZIP file and unpacking it. That needs a program on the server.

## Consequences

- A site with only an SFTP login gets its versions, plugins and themes without any other program.
- If PHP runs as another user and saved something in the agent's own folder, SFTP can't delete that while the agent is out of reach. WPKeep then says that the folder is still there.
