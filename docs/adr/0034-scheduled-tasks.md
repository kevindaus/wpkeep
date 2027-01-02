# 34. Run WordPress's scheduled tasks by asking the website

Accepted, 2 January 2027, as part of the cron plan.

## Context

WordPress looks for overdue tasks only when someone opens a page. On a quiet or fully cached site they run late. With `DISABLE_WP_CRON` and no cron job on the server, visits never start them.

## Decision

- WPKeep opens the site's public `wp-cron.php`, as a cron job with `curl` does. It sends no login, no cookie and nothing about the user, and it says that it is WPKeep.
- It gives no value for `doing_wp_cron`, so WordPress sets its own lock and two runs can't overlap.
- On a live site, the user confirms first. The run is kept in the log of changes.
- It doesn't start while WPKeep changes or backs up the site, and changes wait for it. Reads go on, and a backup may start, because a visit could make WordPress do the same at any time.
- Over SSH, `cron.status` lists the tasks that are more than a minute late, whether `DISABLE_WP_CRON` is on, and where WordPress is. It leaves plugins and themes out and runs nothing.
- If WordPress is in a folder of its own, WPKeep takes only that folder from the site's answer, and only if the host is the same. A site can't send WPKeep to another server.
- After 30 seconds WPKeep stops waiting. WordPress finishes its tasks anyway.
- WPKeep shows the line for the server's own cron, and doesn't add it.

## Alternatives

- `wp cron event run` over SSH. It has no web time limit, but works only with SSH. Before WP-CLI 3.0 it ignores WordPress's lock, and in a trial one task ran twice.
- Add the cron job over SSH. It would also work while WPKeep is closed, but it changes the server, and hosting panels can overwrite it.

## Consequences

- An answer doesn't prove that a task ran, because WordPress says the same when another run holds the lock. WPKeep says that it asked, and with SSH it reads the tasks again.
- A task that crashes stops the ones after it until a later run, at least a minute away.
- WordPress starts its own automatic updates from a task, so a run can install them without a backup by WPKeep.
- Hosts and firewalls can block the address.
- In a network of sites, only the main site's tasks run.
