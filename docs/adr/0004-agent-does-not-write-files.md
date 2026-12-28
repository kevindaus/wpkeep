# 4. The agent has no file-write operation

Accepted, 28 December 2026.

## Context

The agent must not run arbitrary PHP. Writing a PHP file achieves the same thing.

## Decision

The agent reads files only. Writes need SFTP.

## Alternatives

Block PHP extensions. This is fragile, because servers can be set to run other extensions as PHP.

## Consequences

A site with only the agent has no file editing.
