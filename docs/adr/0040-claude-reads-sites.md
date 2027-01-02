# 40. Let Claude read the sites that the user shares

Accepted, 2 January 2027, as part of the Claude connection plan. ADR 42 has the changes that Claude can ask for.

## Context

The user wants to ask Claude about their sites, such as which ones still run an old plugin. Claude talks to other programs through MCP. These are live sites of clients, and what Claude reads leaves this computer.

## Decision

Where it runs:

- WPKeep answers on this computer only: on a socket in a folder that only this user can open, or on a named pipe on Windows. There is no server on the internet and no network port.
- A small extension runs inside the Claude app and passes questions on. It holds no secret and decides nothing. It lists the tools even while WPKeep is closed, so that Claude can say why they don't work.
- The extension is JavaScript for the Node.js that comes with the Claude app, in one file. A program of our own would need a signature from Apple.
- MCP lives in the extension, with its official library, because MCP changes often. Between the extension and WPKeep there is one line of JSON each way. A number says whether the two fit together.

What Claude gets:

- Nothing until the user switches the connection on and picks sites. A new site isn't included. A site that wasn't picked looks like one that doesn't exist.
- Four tools that only read. They use a list of their own, so a new operation in WPKeep never becomes a tool by itself.
- Names, addresses, categories, tags, versions, plugins, themes, backups and whether the website is up. Never servers, accounts, folders, logins, files or the recovery code. WPKeep's error messages can name a server, so Claude gets general ones.
- Names from a site lose hidden characters, are cut after 100 characters, and come with a note that they are data. A hacked site could still try to talk to Claude. That is why no tool changes anything without the user's click.
- While WPKeep is locked, Claude gets nothing.

Setting it up:

- A panel in WPKeep picks the sites, makes the extension and opens it in the Claude app, which asks before it installs it. WPKeep never changes the Claude app's settings itself.
- WPKeep shares nothing if the Claude app can't be opened. Switching off removes the socket at once and keeps the choice of sites.
- WPKeep notes the last 200 questions and the sites they were about. If it can't write the note, Claude gets no answer.

Logging in:

- Three tools use only what WPKeep knows already, and say how old it is.
- One tool reads up to three sites again, and at most three are read at once. It closes the connections that it opened. This is the second exception to ADR 17, after scheduled backups. A rejected login is still never repeated without the user.

## Alternatives

- Claude inside WPKeep, in a chat panel. It needs an API key that is billed by use, and a whole chat interface.
- A server on the internet. It would also work in ordinary chats on claude.ai, but it would be a new way in to every site.
- A port on this computer. Web pages and other accounts could reach it, so it would need a password of its own.
- An extension that opens WPKeep's data itself. It would work while WPKeep is closed, but a second program could then open the password store.

## Consequences

- WPKeep must be open.
- Any program that this user runs can ask the same questions as the extension. It gets lists, and no login.
- What Claude reads goes to Anthropic, under the user's own account there.
- The socket works on Linux too, but the Claude app's extensions are for macOS and Windows.
