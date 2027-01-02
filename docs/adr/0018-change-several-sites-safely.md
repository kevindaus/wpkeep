# 18. Change plugins and themes on several sites

Accepted, 30 December 2026, as part of the site browser plan. It brings this part of plugin and theme management forward from Phase 9, over SSH only. ADR 37 changes who decides to go back during a run of updates.

## Context

These are the first operations that change a website. One click can reach many sites, a plugin can break the site it is switched on for, and a connection can break at any moment.

## Decision

- The user picks one exact plugin or theme, or all active plugins. A list shows every site that will change, how many are live, and which sites are skipped and why. Each site and input gets its own confirmation token.
- Before a change, the server is read again. If the plugins or the theme in question aren't as the user saw them, nothing changes.
- Changes load the site's plugins and theme, unlike reads, so that plugins can set up and clean up as they do in the dashboard. If WordPress doesn't start with them, they are left out. That way a plugin that broke a site can still be switched off.
- A change that has started finishes even if the connection breaks. Stopping it could leave a site half changed. It is ended after four minutes, which is sooner than WPKeep stops waiting.
- The exit code isn't trusted. WPKeep reads the plugins or themes again and reports what it finds. The same happens after a lost connection. A failed or uncertain change is never repeated without the user.
- `site.check` starts WordPress with everything switched on. It runs after each change and whenever the plugins are read, and marks a site that doesn't start.
- **Put back as before** switches exactly the plugins that differ from before. Plugins that need each other get another turn, one by one, for as long as that helps.
- Three sites at a time. Stopping leaves out the sites that haven't started.
- A network of several sites (multisite) is refused for now.

## Alternatives

- Keep leaving plugins out during changes. Safer to run, but plugins would then skip their own cleanup, such as removing scheduled tasks.
- Switch a plugin back off by itself when the site breaks. The site may have been broken before, or by something else, so the user decides.

## Consequences

- `site.check` starts WordPress from the command line. It doesn't open the website, so a plugin that only breaks some pages isn't noticed.
- Putting plugins back runs their activation steps again. Settings that a plugin deletes when it is switched off don't come back. After a change of theme, menus and widgets may need to be placed again.
- Reading a site starts WordPress once more than before.
