# 1. Features call operations, never adapters

Accepted, 28 December 2026.

## Context

Hosts differ, and new adapters will be added.

## Decision

One dispatcher routes named operations to adapter handlers.

## Alternatives

Features choose an adapter. This is faster to start but spreads host-specific code everywhere.

## Consequences

Every operation needs a schema and a common result shape. Behaviour unique to one adapter must be modelled as its own operation.
