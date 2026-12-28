# 7. Keep one vault key per site, with encrypted records

Accepted, 28 December 2026.

## Context

Windows limits a vault entry to 2,560 bytes, and sites must be isolated from each other.

## Decision

The operating system vault holds a small key per site. Credentials are encrypted in SQLite.

## Alternatives

Store every secret directly in the vault. This fails for large keys on Windows.

## Consequences

Losing the vault entry means entering that site's credentials again. The encryption must come from an established library.
