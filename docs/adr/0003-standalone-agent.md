# 3. Run the agent as a standalone file

Accepted, 28 December 2026.

## Context

The agent could be a WordPress plugin with a REST route, or its own PHP file.

## Decision

A standalone file that loads WordPress only after a request is verified. It sits in a folder with a random name and no leading dot, because web servers often refuse requests for dotfiles.

## Alternatives

A plugin is easier to install. It stops answering when another plugin breaks WordPress, and it loads WordPress for every unverified request.

## Consequences

Hosts that block direct access to PHP files cannot use it. If testing finds that common, a plugin wrapper around the same code can be added.
