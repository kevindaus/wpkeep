# 36. Judge a site's health by WPKeep's own short list

Accepted, 2 January 2027, as part of the site health plan.

## Context

WordPress has a Site Health screen. Kevin wants to see the same kind of problems for all sites at once, over SSH and through the agent, without changing a site.

## Decision

- WPKeep has its own short list of checks. `site.health` returns settings and judges none of them. The rules are in `wpkeep_core::health`, so every connection leads to the same findings.
- A finding is a **problem** if it needs fixing soon: errors shown to visitors, a public error log, a certificate about to end, registration as an administrator or editor, an address without HTTPS. The rest is **advice**: an `http://` address that doesn't lead to HTTPS, PHP without security fixes, scheduled tasks more than an hour late, and a live site that asks search engines to stay away.
- What can't be read is listed as unknown. It never counts as healthy.
- Over SSH, only named settings are read from `wp-config.php`. If the error log is somewhere unusual, WPKeep learns that, but not where.
- What the settings don't show, WPKeep looks up as any visitor can, without a login or a cookie: when the certificate ends, whether the `http://` address leads to HTTPS, and whether anyone can open `wp-content/debug.log`. It asks only for headers, so it never downloads the log.
- A certificate ends soon with less than 14 days left, or less than a fifth of its lifetime if that is shorter. Renewal normally comes earlier, and lifetimes get shorter.
- The address is the one that the user entered. From what the site says, only the folder of WordPress is used, as in ADR 34.
- Scheduled tasks come from `cron.status` (ADR 34).
- Version 0.2.0 of the agent answers `site.health` and `cron.status` too, with the same answers as over SSH. It sends settings by name and never the path of a log.
- A site is checked when its tab opens, when the user reads it again, and when several sites are read at once. Nothing runs in the background. A site with SFTP alone only gets the checks from outside.
- What was read is saved, and judged each time it is shown. So a certificate can come close to its end, and a site can become a live one, without a new check.
- Only open problems count in the Attention filter. The Health filter also shows advice.
- The user can ignore a finding on one site, and show it again. Only the site and the name of the check are saved.
- The list of PHP versions and their last days is in the code and has to be kept up to date.

## Alternatives

- WordPress's own checks through `wp site-health`. It needs WP-CLI 3. In a trial it stored two values on the site, and it calls wordpress.org and the site itself.
- Report how much data WordPress loads for every page. Three versions of WP-CLI gave three different answers.

## Consequences

- What an agent may do is fixed when it is added (ADR 25). An agent from before 0.2.0 has to be removed and added again for these checks. An update alone isn't enough.
- Unlike WP-CLI, the agent doesn't start overdue tasks when it reads.
- A firewall that refuses WPKeep leaves these checks unknown. A log in an unusual place is unknown too.
- A certificate that has already ended stops the connection, so these checks are unknown. The uptime check (ADR 22) reports that site as broken and says why.
- Plugins are left out of the read. A plugin that changes one of these settings while it runs can make a finding wrong.
- Starting WordPress over SSH also starts its overdue scheduled tasks, unless `DISABLE_WP_CRON` is on. That is so for every read through WP-CLI, and for every visitor. The read itself stores nothing.
- Over SSH, the PHP version is the command line's. The finding says so.
- A PHP version newer than the list is unknown until WPKeep is updated.
