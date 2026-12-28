# 5. Use WP-CLI through fixed templates only

Accepted, 28 December 2026.

## Context

WP-CLI can run any PHP through `wp eval`, `--exec` and `--require`.

## Decision

Each SSH handler owns its command template. There is no raw command operation, and WP-CLI never runs as root. When only a root login exists, WPKeep switches to the site's file owner first.

## Alternatives

An expert console, off by default.

## Consequences

Every new command needs a release.
