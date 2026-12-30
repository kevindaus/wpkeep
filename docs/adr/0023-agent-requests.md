# 23. How the agent decides what to trust

Accepted, 30 December 2026, as part of the Phase 4 plan.

## Context

Anyone can send requests to the agent, and other management plugins had sign-in flaws in 2026. One accepted signatures made with an empty key. Another joined signed values without a separator, so a signature for one step worked for another. ADR 2 chose Ed25519, and this record says how it is used.

## Decision

- A signed text starts with its purpose and has one value on each line. Requests and answers have different purposes.
- A request counts once. The agent notes it by creating a file, which only one of several identical requests can do. The file's name holds the request's own time, so a wrong clock on the server's disk doesn't matter.
- If the agent can't read its settings or write its notes, it refuses everything.
- A stranger gets the same empty 401 for every reason. The reason goes to the agent's log.
- WPKeep believes only an answer that the agent signed for this request, whatever the HTTP status. A crash in WordPress changes the status to 500, and the agent can still say what happened.
- WPKeep doesn't follow redirects and has no way to ignore a certificate problem.
- Settings and notes are text behind a line that stops PHP. The agent never runs a file that it wrote.
- A list names every PHP function the agent may call, and a check fails on any other.
- The app's private key for an agent can sign, and no other part of WPKeep can read it out.

## Alternatives

- A list of forbidden functions. It misses what nobody thought of.
- Notes in WordPress's database. WordPress would have to start before a request is proven genuine.
- Telling the app why a request was refused. It would tell strangers too.

## Consequences

- The app can't always tell why it was refused. It works out a wrong clock from the server's `Date` header.
- A new PHP function needs a change to the list, which makes it visible in a review.
- If the agent's disk is full, the agent stops working.
