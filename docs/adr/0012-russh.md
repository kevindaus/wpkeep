# 12. Use russh for SSH

Accepted, 29 December 2026.

## Context

WPKeep needs an SSH library that behaves the same on Linux, Windows and macOS, and that meets servers it cannot trust.

## Decision

Use russh, which is written in Rust, at an exact version and only inside `wpkeep-ssh`. SHA-1, CBC, 3DES, DSA and compression are left out of the build. WPKeep also names the host key algorithms it accepts, because russh would allow SHA-1 signatures by default.

## Alternatives

- **libssh2** is written in C. Four high-severity flaws were published in July 2026, one of them a memory overflow before login.
- **The system's own `ssh` program** differs per computer, and handing it a password safely is awkward.

## Consequences

- russh changes often and had several advisories in 2026. The weekly dependency check reports new ones.
- russh runs each connection in the background and keeps it open when WPKeep gives up early. `wpkeep-ssh` closes the socket itself.
- Very old servers are refused with an explanation.
