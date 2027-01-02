# 41. Update everything on a site

Accepted, 2 January 2027, as the second part of the automatic updates plan. The rules of ADR 18, 19 and 35 apply to each update.

## Context

WPKeep could update one plugin, theme or WordPress at a time, with a backup before each. Ten updates on a site meant ten backups and ten clicks. The steps also ran in the window, so a schedule couldn't use them.

## Decision

- The user picks sites and sees every update with its old and new version. They agree to exactly that list.
- The run is in the Rust core and is the same one that the schedule will use. The window only starts it, shows it and stops it.
- A run checks the site, makes one backup, and updates plugins, then themes, then WordPress. After each update it checks the site again.
- The check starts WordPress with everything switched on and opens the home page. A home page that gives no clear answer doesn't count as broken, because a firewall may keep only WPKeep out.
- A site that already has a problem is left alone. A run ends when the site has a problem, when nobody knows how an update ended, or when the connection fails. If an update fails and nothing changed, the next one still gets its turn.
- A big release of WordPress is left out and named in the list. The user can choose it on its own.
- The site belongs to the run from start to end. The dispatcher refuses every other change and WPKeep makes no other backup or restore there. Reading stays possible.
- Sites on one server take turns, and three servers run at once. Stopping lets the current update finish.
- WPKeep doesn't update itself while a run is active.

## Alternatives

- Let WP-CLI update all plugins with one command. Faster, but nobody would know which one broke the site.
- Keep the steps in the window and have the schedule do them again in Rust. Two versions of the same rules would drift apart.

## Consequences

- A site with many updates takes longer, because each check takes a few seconds and a look at the home page.
- If the site breaks, the update that did it is known, but the user still has to repair it. The next part puts a plugin or theme back.
- How the runs went is forgotten when WPKeep closes. The history comes with the schedule.
