# 42. Claude asks, and the user's click makes the change

Accepted, 2 January 2027, as the last part of the Claude connection plan. ADR 40 has the connection itself.

## Context

The user wants Claude to help with updates and not only to list them. Claude reads names and texts that a hacked site controls, so it may ask for something that the user never wanted. The Claude app can also be told to always allow a tool.

## Decision

- Claude can ask for four things on a shared site: install updates of plugins and themes, switch plugins, switch the theme, and make a backup. There is no tool for WordPress itself, restoring, deleting, files, logins, settings or sites.
- A tool only files a request. WPKeep shows it, and only a click on Allow there starts it. That is true for every site, staging too. The Claude app's own permissions change nothing about it.
- The click is a command of WPKeep's window. The connection to Claude has no such tool, so Claude can't answer its own request.
- WPKeep builds the question from what it knows about the site. Claude gives only ids, never the names or versions that the user reads. The user sees the id beside each name, because a site chooses its names.
- The click approves exactly that list. If the site has other versions by now, it refuses.
- Allow can't be clicked in the first second, because the question may appear under the mouse.
- A request ends after five minutes, when the site isn't shared any more, when the connection is switched off and when WPKeep closes. Three can wait at most, so that nobody learns to click without reading.
- Updates run as in ADR 41, with a backup before and a check after each. After switching a plugin or theme, WPKeep checks whether WordPress still starts.
- Claude can ask how a request went. It gets the state and a general reason, never the message of a server.
- The history keeps what Claude wanted to change, what the user answered and how it ended.

## Alternatives

- Let the user trust some sites or changes for good. Less to click, but a hacked site could then use that trust through Claude.
- Wait inside the tool until the user clicks. The Claude app gives up after a while, and then nobody would know whether the change still comes.
- Ask in the Claude app. It shows what Claude says it will do, which isn't always what the tool gets.

## Consequences

- A program that runs as this user and controls the screen could click Allow. It could also use WPKeep directly.
- The user has to switch to WPKeep. Its icon asks for attention.
- After a restart, WPKeep can't say how an update that was running ended. The history of updates can.
