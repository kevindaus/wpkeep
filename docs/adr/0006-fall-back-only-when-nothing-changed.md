# 6. Fall back only when nothing has changed

Accepted, 28 December 2026.

## Context

Repeating a half-finished change through another adapter can apply it twice.

## Decision

Every error states its effect on the site. Automatic fallback requires an effect of none.

## Alternatives

Always fall back. This looks more reliable and is less safe.

## Consequences

Some failures ask the user to act when an automatic retry might have worked.
