# 34. Run WordPress's scheduled tasks by asking the website

Accepted, 2 January 2027, as part of the cron plan.

## Context

WordPress looks for overdue tasks only when someone opens a page. On a quiet or fully cached site they run late. With `DISABLE_WP_CRON` and no cron job on the server, visits never start them.

## Decision

- WPKeep opens the site's public `wp-cron.php`, as a cron job with `curl` does. It sends no login, no cookie and nothing about the user, and it says that it is WPKeep.
- It gives no value for `doing_wp_cron`, so WordPress sets its own lock, which keeps a second run away while one is going on.
- On a live site, the user confirms first. The run is kept in the log of changes.
- It doesn't start while WPKeep changes or backs up the site, and changes wait for it. Reads go on, and a backup may start, because a visit could make WordPress do the same at any time.
- Over SSH, `cron.status` lists the tasks that are more than a minute late, whether `DISABLE_WP_CRON` is on, and where WordPress is. It leaves plugins and themes out and runs nothing.
- Each start of WP-CLI also starts WordPress's overdue tasks, as a visit does, or leaves the lock set for a minute without running any. WPKeep switches that off in every command, so that reading a site stays a read and a restore isn't disturbed.
- If WordPress is in a folder of its own, WPKeep takes only that folder from the site's answer, and only if the host is the same. A site can't send WPKeep to another server.
- After 30 seconds WPKeep stops waiting. WordPress finishes its tasks anyway.
- WPKeep shows the line for the server's own cron, and doesn't add it.

Blocked addresses:

- If the address is refused, missing or answers with a page, WPKeep runs `wp cron event run --due-now` over SSH instead, by the same agreement. If WPKeep can't reach the site at all, it doesn't.
- This needs WP-CLI 3.0 or newer, which respects WordPress's lock. It starts the site's plugins, because they hold the tasks.
- It takes at most 10 minutes, and then a running task is cut off. Changes to the site wait for it.
- It tries the address first each time, so a site whose block is lifted goes back to it.

Automatic runs:

- They are off until the user chooses 5, 15 or 60 minutes, for all live sites or for one site. That choice is the agreement for each run, so WPKeep doesn't ask again.
- The setting for all sites covers only live ones. A copy for testing can hold the tasks and customers of the real site, so it runs only with a setting of its own.
- They happen while WPKeep is open, for four sites at a time. A site that wasn't asked since WPKeep opened is asked at once.
- A paused site is left alone. A site that WPKeep is changing or backing up is asked once that is done.
- They leave no record in the log of changes, which they would fill. WPKeep keeps the last result of each site until it closes.
- WPKeep remembers the folder of WordPress from the last time that it read the tasks.

## Alternatives

- Only `wp cron event run` over SSH. It has no web time limit, but works only with SSH. Before WP-CLI 3.0 it ignores WordPress's lock, and in a trial one task ran twice.
- Add the cron job over SSH. It would also work while WPKeep is closed, but it changes the server, and hosting panels can overwrite it.

- One schedule shared with backups and updates. They start at a time of the day and are made up for when missed, while this only looks at how long ago a site was asked.

## Consequences

- An answer doesn't prove that a task ran, because WordPress says the same when another run holds the lock. WPKeep says that it asked, and with SSH it reads the tasks again.
- WordPress's lock has a gap. In a trial, two requests within the same few milliseconds both ran one task, once the lock of a crashed run was a minute old. A visit and a cron job can do the same. One WPKeep asks a site only once at a time by itself.
- A task that crashes stops the ones after it until a later run, at least a minute away.
- WordPress starts its own automatic updates from a task, so a run can install them without a backup by WPKeep.
- Hosts and firewalls can block the address, and without SSH WPKeep then can't help.
- In a network of sites, only the main site's tasks run.
