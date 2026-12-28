# 2. Sign agent requests with Ed25519

Accepted, 28 December 2026.

## Context

The original brief specified HMAC-SHA256. An HMAC key must be readable by PHP on the host, so every plugin can read it too.

## Decision

The desktop signs with a private key, and the site stores only the public key.

## Alternatives

HMAC-SHA256, which needs fewer host features. Mutual TLS, which shared hosts rarely allow.

## Consequences

A leaked site backup gives no control over the agent. Hosts without PHP sodium use the slower sodium_compat library that comes with WordPress.
