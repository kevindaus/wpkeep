# 11. Update the app from GitHub releases

Accepted, 28 December 2026.

## Context

Installed copies must offer a new version as soon as a release exists on GitHub. An updater can replace the whole app, so whoever controls it controls every copy and the credentials in it.

## Decision

Use Tauri's own updater with the releases of the public repository.

- An installed copy accepts only a package signed with WPKeep's key, for exactly the version announced. A changed `latest.json` therefore cannot pass off an old release as a new one.
- The key exists only in a protected GitHub environment and in the owner's backup. The jobs that build the app run code from every dependency, and never see it.
- The user starts each update. Running operations finish first, new ones are refused, and the database is copied.

## Alternatives

- A separate update server, which allows a gradual release but must be run, paid for and protected.
- Installing without asking, which could interrupt work on a site.
- A separate public repository for releases, which was needed only if the code were private.

## Consequences

- Losing the key means that every user must install the app by hand once more.
- GitHub learns the network address of each copy that looks for updates. WPKeep sends nothing else about the user.
- On Linux only the AppImage can update itself.
