# 29. Ask before showing files with secrets

Accepted, 30 December 2026, as part of the Phase 5 plan.

## Context

Some of a site's files hold its passwords and keys. Opening one by accident could show them on a shared screen. Other files are too large for memory.

## Decision

- Files that can hold secrets are read by an operation of their own, `files.read_private`, and the user agrees each time. That covers `wp-config.php`, `.env`, private keys, their copies such as `wp-config.php.bak`, and the folder of WPKeep's agent. `files.read` and `files.download` refuse them.
- The name of the file itself decides, also when a link with another name leads to it. The adapter checks this, because only it knows where a link leads.
- What such a file holds is never logged or kept.
- WPKeep shows text up to 1 MB. Anything else can be downloaded.
- A download goes straight to a file on this computer and never through the interface. It has another name until it is complete, so a cut download never replaces a file. It stops when nothing arrives for a minute. At most two run at once per site, because hosts limit this.

## Alternatives

- Looking for passwords inside files. That gives false safety, and WPKeep would have read the file by then.
- Letting private files be downloaded after a confirmation. That would leave an unencrypted copy of the passwords on this computer.

## Consequences

- A file with secrets and an unusual name is shown without a question.
- A private file that isn't text, or that is larger than 1 MB, can't be opened in WPKeep.
