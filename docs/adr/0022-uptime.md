# 22. Check whether websites are up without logging in

Accepted, 30 December 2026.

## Context

WPKeep connects to a site only when the user opens it (ADR 17), so its list can't tell that a site is down. SSH is also the wrong test: the server can answer while visitors see an error. Logging in to 170 sites again and again would load shared servers, and could get the user's address blocked.

## Decision

- While WPKeep is open, it asks each site for its public home page every 5 minutes, four sites at a time. It sends no login, no cookie and nothing about the user, and it says that it is WPKeep.
- It reads the whole page, so that the site can finish and cache it.
- **Down** means that the home page has an error or is missing or blank, sends visitors in a circle or to WordPress's setup, has an invalid certificate, or doesn't answer in 20 seconds.
- A site is down only after a second try 20 seconds later also fails. **Check website** believes the first answer, because the user is looking.
- **Can't tell** is for answers that visitors may not get, such as error 403 or a firewall's test for humans. These sites don't ask for attention.
- When a site gives no answer, WPKeep asks github.com, where it already looks for its own updates. If that fails too, this computer is offline, and nobody knows about the site.
- A paused site isn't checked.
- Results stay in memory. After a restart they would be old, and new ones come within a minute or so.

## Alternatives

- An uptime service on the internet. It also works while the computer is off and can send a message, but it needs an account and a list of the user's sites.
- Asking for the headers only. Many sites and firewalls answer that differently, and it doesn't find a blank page.

## Consequences

- Nobody is told about a site that goes down while WPKeep is closed.
- Each site gets up to 288 more page views a day. One without a page cache builds the page each time.
- A broken page other than the home page isn't noticed. Neither is a home page that shows an error but says that all is well.
- A site that only this computer can't reach also shows as down.
