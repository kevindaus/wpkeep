# Architecture decision records

Each record is dated the day Kevin Florenz Daus approved it.

1. [Features call operations, never adapters](0001-features-call-operations.md)
2. [Sign agent requests with Ed25519](0002-ed25519-agent-requests.md)
3. [Run the agent as a standalone file](0003-standalone-agent.md)
4. [The agent has no file-write operation](0004-agent-does-not-write-files.md)
5. [Use WP-CLI through fixed templates only](0005-fixed-wp-cli-templates.md)
6. [Fall back only when nothing has changed](0006-fall-back-only-when-nothing-changed.md)
7. [Keep one vault key per site, with encrypted records](0007-one-vault-key-per-site.md)
8. [Build a minimal dispatcher in Phase 2](0008-minimal-dispatcher-in-phase-2.md)
9. [Offer manual upload before FTPS](0009-manual-upload-before-ftps.md)
10. [Build the desktop app on Tauri 2](0010-tauri-2.md)
11. [Update the app from GitHub releases](0011-updates-from-github-releases.md)
12. [Use russh for SSH](0012-russh.md)
13. [Confirm every new server, and copy keys into the vault](0013-ssh-trust-and-keys.md)
14. [Run fixed commands, never as root on a site's code](0014-running-commands.md)
15. [Read WordPress through WP-CLI and trust none of its output](0015-reading-wordpress.md)
16. [Replace passwords with one WPKeep key for all servers](0016-one-key-for-all-servers.md)
17. [Connect to a site only when the user opens it](0017-connect-when-opened.md)
18. [Change plugins and themes on several sites](0018-change-several-sites-safely.md)
19. [Update plugins and themes before backups exist](0019-update-without-a-backup.md)
20. [Build the interface from design tokens with Tailwind](0020-design-system.md)
