# 24. Read WordPress by starting it quietly

Accepted, 30 December 2026, as part of the Phase 4 plan.

## Context

The agent has to give the same data as WP-CLI over SSH (ADR 15). It should also answer when a plugin is broken, because that is when someone opens WPKeep.

## Decision

- To read, the agent starts WordPress without plugins and without the theme. It does this with early filters inside its own request, so nothing on the site changes and visitors notice nothing.
- `site.check` starts everything, as for a visitor, and reports what stopped it.
- WordPress sees a visit to the home page. The agent's own request, headers and signature are out of its sight.
- What the site prints is thrown away, also what it prints at the end.
- The agent sends a reason from a fixed list, and at most the name of a function, a file and a line. The text of a PHP error can hold passwords, so it stays on the server. WPKeep checks those names again and writes the sentence.
- A read doesn't start the site's scheduled work, and doesn't ask wordpress.org for updates. It shows what WordPress last noted.
- The list of plugins leaves out must-use plugins and drop-ins, as it does over SSH.

## Alternatives

- Read the database and files without WordPress. That would rebuild WordPress's own rules, and get them wrong for some sites.
- Start everything for each read. One broken plugin would then hide the list that shows it.

## Consequences

- Must-use plugins, some drop-ins and `wp-config.php` still run. If one of them is broken, the agent can only say so.
- Must-use plugins and drop-ins run beside the agent and could change what it answers. A site's own code was never kept out by the agent.
- Each read starts WordPress once, which takes about as long as one page.
- `site.check` can succeed for a page that then fails, because it stops once WordPress has started.
