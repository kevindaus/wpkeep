# 26. Signed updates of the agent

Accepted, 30 December 2026, as part of the Phase 4 plan.

## Context

An agent on a site without SSH can only be updated through itself. Whoever can do that can run code on the site, so a stolen copy of WPKeep's key for the site must not be enough. A bad update must not leave an agent that can't be reached, because then only the host's file manager helps.

## Decision

- The maker of WPKeep signs a list with the version, the hash of each file, the oldest PHP and the last day it may be installed. The agent has the public keys in its own code, and checks the list again at every step.
- The signature is OpenSSH's own format, made by `ssh-keygen -Y sign`. The private key stays in a file that `ssh-keygen` made and protects with a passphrase, and no code of WPKeep's ever reads it. The agent needs about ten lines to check it.
- There are two keys. The spare takes over if the first is lost. A release that is signed with the spare can take a stolen key out of every agent.
- `agent.php` only picks a version and never changes. A release that needs another one is refused, and the agent has to be installed again.
- The new version arrives in `incoming/`. WPKeep asks it questions there while the old one stays in use. Then the folders change names, and WPKeep asks again. If the answer is wrong, the old version, now in `previous/`, puts itself back.
- Both folders can be reached for an hour at most, and `previous/` is deleted as soon as the new version works. Otherwise a flaw that an update repairs would stay open.
- PHP can keep code in memory without looking at the file again. After each change of names the agent tells it to forget these files. A host that forbids this gets its old version back.
- WPKeep replaces its own key for a site in two steps. The new key signs its offer, and the old one works until the first request with the new one. An offer ends after ten minutes.

## Alternatives

- Our own signing program with its own key file. More code around the most important key, with no gain.
- GitHub signs releases. Someone who takes over the account could then send code to every site.
- Replace the files one by one. A server that stops in the middle leaves a mix of two versions.
- A file that says which folder is in use. The agent would then load code from a path that isn't fixed, which the check for forbidden functions exists to prevent.

## Consequences

- An agent takes no updates before the two public keys are in `agent/src/ReleaseKeys.php`, and the first agents on real sites must have them.
- A release has to be signed again at least once a year, also without changes.
- If the server stops between two changes of names, the next request repairs it.
- The agent's own key isn't replaced by itself. Installing the agent again makes a new one.
