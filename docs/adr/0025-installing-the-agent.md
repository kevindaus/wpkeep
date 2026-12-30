# 25. Install, pair and remove the agent

Accepted, 30 December 2026, as part of the Phase 4 plan.

## Context

The agent's files may travel by SSH, through a host's file manager or by email to a colleague. So they must be worthless to a thief. The agent must also know which site it belongs to, because sites get copied and moved.

## Decision

- WPKeep makes a key pair for each site. The files hold only the public half and a random folder name.
- The agent makes its own key when the first signed request arrives. WPKeep takes that key on trust, because HTTPS says that this is the site.
- The user looks at the site's address and name and agrees. Until then the agent answers nothing but pairing and removal, and after a day not even that.
- Before pairing ends, WPKeep opens the agent's private files as a visitor. If one of them shows its content, pairing stops.
- The agent keeps its key, notes and log beside the website's folder, where no visitor gets. If the host doesn't allow that, or lets everyone write there, it keeps them in its own folder, behind a line that stops PHP. Its settings stay in its own folder, because nothing in them is secret.
- The agent remembers the site's address and database. If either changes, it only says who it is until the user agrees to the change. A move to HTTPS isn't a change.
- Removing starts at the agent: it refuses everything from that moment, then deletes its key, its settings and the files it knows by name. Over SSH, WPKeep deletes the folders as well, which also works for a broken agent.
- `.htaccess` uses only rewrite rules, as WordPress's own does. The usual access rules make some hosts answer every request with an error.
- Over SSH, files belong to the owner of the site. WPKeep compares the hash of each one with what it sent.

## Alternatives

- A one-time secret in the files. It has to be replaced at pairing, and is worth stealing until then.
- Private files outside the website only. Many shared hosts don't allow it.
- Tying the agent to a host name for good. Sites move legitimately.

## Consequences

- An agent can only be paired with the computer that made its files. A second computer needs its own agent.
- If the account's home folder is lost and only the website comes back, the agent has no key and has to be installed again.
- A copy of a site beside the original shares the agent's private folder. It has another address, so it is refused. It needs its own agent, and its copied agent folder should be deleted by hand: removing it through WPKeep would end the original's pairing too.
- If PHP can't write to the agent's folder or beside the website, pairing stops and says so.
