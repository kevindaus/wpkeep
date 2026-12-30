# 19. Update plugins and themes before backups exist

Accepted, 30 December 2026, as part of the site browser plan. The rules of ADR 18 apply here too.

## Context

Kevin wants to update plugins and themes on several sites now. Backups come later in the roadmap, so an update that goes wrong can't be undone from WPKeep.

## Decision

- The confirmation says that WPKeep makes no backup first, and shows the old and the new version for each site.
- An update names both versions. Just before it, a dry run of the same WP-CLI command shows what the site would really install. If either version is another one by now, nothing changes.
- WordPress downloads and installs the package, as it does in the dashboard. WPKeep passes no address and no package.
- Afterwards WPKeep reads the version again. A plugin or theme that is gone, or that kept its version although WordPress reported success, is shown as needing a check.
- Updates that a site lists but can't install, because of its PHP or WordPress version or a missing licence, don't count as updates.

## Alternatives

- Wait for backups. Safer, but these updates happen by hand today, also without WPKeep's checks.
- Always install the newest version. The user would then agree to one version and get another.

## Consequences

- WPKeep shows the updates that the site itself last found. WordPress normally looks twice a day. An update that a paid plugin only reports while it is running may be missing.
- Since ADR 21, WPKeep makes a backup before each update unless the user turns that off. The confirmation says which of the two applies.
- There is no **Put back as before** after an update. If WordPress no longer starts, the plugin can still be deactivated.
