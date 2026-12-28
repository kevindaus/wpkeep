# 9. Offer manual upload before FTPS

Accepted, 28 December 2026.

## Context

Some shared hosts offer neither SSH nor SFTP.

## Decision

WPKeep prepares the agent bundle and guides the user through the hosting panel's file manager.

## Alternatives

An FTPS adapter, which is a fourth protocol to secure. Plain FTP is ruled out because it sends passwords unencrypted.

## Consequences

WPKeep cannot check the agent's files independently on those sites. An FTPS adapter can be added later without changing features.
