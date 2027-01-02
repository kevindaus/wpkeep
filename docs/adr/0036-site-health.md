# 36. Judge a site's health by WPKeep's own short list

Accepted, 2 January 2027, as part of the site health plan.

## Context

WordPress has a Site Health screen. Kevin wants to see the same kind of problems for all sites at once, over SSH and through the agent, without changing a site.

## Decision

- WPKeep has its own short list of checks. `site.health` returns settings and judges none of them. The rules are in `wpkeep_core::health`, so every connection leads to the same findings.
- A finding is a **problem** if it needs fixing soon: errors shown to visitors, registration as an administrator or editor, an address without HTTPS. The rest is **advice**: PHP without security fixes, scheduled tasks more than an hour late, and a live site that asks search engines to stay away.
- What can't be read is listed as unknown. It never counts as healthy.
- Over SSH, only named settings are read from `wp-config.php`. If the error log is somewhere unusual, WPKeep learns that, but not where.
- Scheduled tasks come from `cron.status` (ADR 34).
- The list of PHP versions and their last days is in the code and has to be kept up to date.

## Alternatives

- WordPress's own checks through `wp site-health`. It needs WP-CLI 3. In a trial it stored two values on the site, and it calls wordpress.org and the site itself.
- Report how much data WordPress loads for every page. Three versions of WP-CLI gave three different answers.

## Consequences

- Plugins are left out of the read. A plugin that changes one of these settings while it runs can make a finding wrong.
- Starting WordPress over SSH also starts its overdue scheduled tasks, unless `DISABLE_WP_CRON` is on. That is so for every read through WP-CLI, and for every visitor. The read itself stores nothing.
- Over SSH, the PHP version is the command line's. The finding says so.
- A PHP version newer than the list is unknown until WPKeep is updated.
