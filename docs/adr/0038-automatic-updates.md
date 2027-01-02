# 38. Automatic updates on a schedule

Accepted, 2 January 2027, as the last part of the automatic updates plan. The runs themselves follow ADR 37 and 41.

## Context

Updates wait until the user opens WPKeep and installs them. Sites can stay behind for weeks, also when an update closes a security hole.

## Decision

**What the user agrees to**

- Automatic updates are off at first. Switching them on is a standing permission, so WPKeep names every site and says how many are live, and the user confirms that list. A site that is added later isn't part of it.
- One set of settings is for all sites, and a site can have its own: plugins, themes, which releases of WordPress, when, and what is never updated. Small releases of WordPress are the usual choice, because WPKeep can't go back from any.
- The user needs the recovery code first, as for scheduled backups.

**A run**

- The schedule is the one of backups (ADR 21): this computer's time, while WPKeep is open, a missed one starts at the next start, and three tries after failures that changed nothing.
- WPKeep logs in and asks the site what it has now. Without updates the run ends there, with no backup. Otherwise it is the same run as one by hand.
- Three sites at once, never two on one server, and not while a backup or restore uses the site or its server. Connections that a run opened are closed again. Paused sites, networks of sites and sites without SSH are left out.

**After a problem**

- If an update broke a site, ended halfway or can't be judged, automatic updates stop for that site until the user has looked and lets them go on. That is also true if the old version is back and after a run that the user started. The list shows these sites under Attention.
- WPKeep doesn't try a version again that broke the site, or that failed in two finished runs. The user still can. A newer version gets its chance.
- Each step is saved before it starts. If WPKeep is closed during an update, the next start marks that update as unknown and stops that site.

**History**

- WPKeep keeps the last 100 runs of each site, by hand or not. Of the looks that found nothing, only the newest stays.

WordPress's own automatic updates stay as they are. WPKeep reads whether the site installs new releases of WordPress by itself, and shows it. A plugin can change that in ways that WPKeep doesn't see.

## Alternatives

- Switch on WordPress's own automatic updates. They also work while WPKeep is closed, but make no backup, and WPKeep wouldn't know what happened.
- Cover every site, also new ones. Less to do for the user, but nobody would have agreed to change that site.
- Go on with the other updates after one broke the site and was put back. The database may have changed, so the next problem would be hard to explain.

## Consequences

- While WPKeep is closed, nothing is updated.
- A paid plugin without a licence offers no update that works. It fails twice and is then left alone until its next version.
- If the connection fails right after an update, WPKeep can't check the site and stops its automatic updates, though nothing may be wrong.
- Installing a release that the site found half a day ago is normal. WPKeep uses what WordPress knows, and doesn't ask for updates itself.
