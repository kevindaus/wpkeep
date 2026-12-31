# 33. Edit files and put old versions back

Accepted, 31 December 2026, as part of the Phase 5 plan.

## Context

One wrong character in a PHP file can stop a whole site, and then WordPress can't help. WPKeep already keeps what it replaces or deletes. Now users need to edit a file, notice a mistake, and go back.

## Decision

Editing:

- The editor is a plain text field for files up to 1 MB in UTF-8. It adds no library. Text from a site is never shown as HTML.
- A text field knows only one kind of line ending. WPKeep remembers which one the file has and writes it again. It says so if a file mixes them.
- A save says which version the user opened. If the site has another one by now, nothing is saved, and the user chooses whose text stays. If the site has exactly the text that was sent, an earlier answer was lost and the save counts as done.
- Files that can hold passwords open only after a question, each time. A live site asks before each save.
- A tab with unsaved text asks before it closes.

Checking the site:

- After a change to PHP, `.htaccess` or PHP settings, WPKeep opens the home page. It waits three seconds first, because PHP uses the old code for about two seconds more. It adds a random `wpkeep-check` to the address, because a page cache would show the page from before.
- If the home page doesn't work, WPKeep offers the old version. It doesn't put it back by itself, because the cause can be elsewhere.

Putting back:

- It goes through the same steps as any other change, so what is there now is kept first. Undoing can be undone.
- A file comes back with the rights it had, or takes those of the file that it replaces.
- A folder is put together under a temporary name and then renamed. So all of it is there or nothing. If the connection is cut, the next change removes the rest.
- A folder never replaces or joins what is there.
- WPKeep has read and checked the whole copy before the new file or folder takes its place.
- Links are made again. Some servers give a link's target as this account sees it, which is wrong for WordPress. If the target is in the site, WPKeep writes it relative to the link.

## Alternatives

- An editor with colors, such as CodeMirror. It is more comfortable, but it is a large dependency that handles text from strangers. It can come later.
- Checking PHP on the server before saving. Without commands that isn't possible, and a file can be correct alone and still stop a site.
- Putting the old version back by itself after a failed check. A site can be down for other reasons, and the user would lose work without knowing why.

## Consequences

- The check sees only the home page. A mistake that shows only elsewhere, such as in the dashboard, isn't noticed.
- A host's cache that ignores the address can still hide a mistake.
- Closing the whole app doesn't ask about unsaved text.
- Dates of files aren't put back.
