# 27. The agent in the app

Accepted, 30 December 2026, as part of the Phase 4 plan.

## Context

The agent can be installed, paired, updated and removed. The app has to lead people through that, also on hosts where they upload the files by hand, and it must survive being closed at any point.

## Decision

- `SiteAgents` in `wpkeep-agent` does all of this. The app's commands only pass things on, so the tests on real servers use the same code as the app.
- A new agent is an ordinary connection from the start, without the agent's public key. That says it isn't paired. Its private key is saved before the files leave this computer. There is no new table.
- Making another agent for a site replaces the one that waits. One that is paired has to be removed first.
- Before the user agrees, the app shows the site's name, address and versions, and warns if they aren't the site it knows.
- When the user accepts a new address or database, the agent hears it first. WPKeep then compares the agent's answer with what the user saw.
- WPKeep replaces its key for a site when the site is used and the key is 90 days old. Reading waits for that, and nothing else uses the agent meanwhile. The new key is saved and noted before the agent hears of it. If WPKeep stops in between, it finds out next time which of the two works. If replacing fails, the old key stays in use.
- Removing asks the agent first, then SSH if there is any. If neither answers, WPKeep forgets the agent only when the user insists, and names the folder that may be left.
- Backups, updates and switching plugins say that they need SSH on a site that only has the agent.

## Consequences

- A thief who has WPKeep's key for a site could replace it and lock the owner out of the agent. The agent only reads, and can be deleted over SSH or with the host's file manager.
- Restoring an old copy of the agent's private folder brings back the key that was in use then. WPKeep no longer has it, so the agent has to be installed again.
- Removing a site from WPKeep leaves its agent on the server, where nobody has its key. The app says so.
- Adding the agent over SSH needs a working SSH connection, which includes WP-CLI. Without WP-CLI, the ZIP file still works.
