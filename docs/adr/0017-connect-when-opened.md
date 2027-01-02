# 17. Connect to a site only when the user opens it

Accepted, 30 December 2026, as part of the site browser plan.

## Context

WPKeep used to connect to every site that isn't paused each time it started. With 170 sites, that is 170 logins at once, often to a few shared servers. Those servers may block an address that logs in so often.

## Decision

- Starting WPKeep logs in nowhere, except for scheduled backups (ADR 21) and automatic updates (ADR 38).
- Opening a site from the list connects it. So does running something on it.
- Tabs that were open before a restart open again, but wait for a click on **Connect**.
- A login that was rejected is still never repeated without the user.
- Unlocking the password store still tries again where only the lock was in the way.

## Alternatives

- Connecting to a few sites at a time in the background. It spreads the load, but still logs in to servers nobody asked about.

## Consequences

- After a start, the list shows sites as not connected yet. A check of the public home page finds sites that are down (ADR 22).
