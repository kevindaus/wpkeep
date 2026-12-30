# 20. Build the interface from design tokens with Tailwind

Accepted, 30 December 2026.

## Context

Kevin designed a look for WPKeep: colours, DM Sans, spacing, a sidebar, cards and a detail panel, to be built with HTML, Tailwind and Alpine.js. The interface was already written in React, with 50 tests.

## Decision

- The interface stays in React. Tailwind builds its styles.
- `ui/src/tokens.css` is the only file that holds colours. Each has a light and a dark value. `ui/tailwind.config.js` maps them, and Tailwind's own colours are removed, so no other colour can slip in.
- Parts that repeat, such as buttons, cards and fields, are classes in `ui/src/styles.css`. Layout that is used once stands in the component.
- Tailwind runs only while building. The app ships one plain style sheet and one font file, both its own, so its content policy stays as strict as it was.
- One click on a site shows its details. A double click or Enter opens and connects it. Only opening logs in.
- Categories are called groups on the screen. The core and the saved data still say category, and `category:` still works in the search.

## Changes to the design

- Four colours are darker than in the design, because their contrast was below WCAG 2.2 AA: the primary blue, both greys for text, and the edge of a field.
- Dark mode stays. The design had only light colours, so WPKeep's dark ones are derived from them.
- A saved password can't be shown again, so there is no button for it.
- There is no bell and no account picture, because WPKeep has no notifications and no accounts.

## Alternatives

- Alpine.js. It would mean writing every screen and test again, for the same look.
- Plain CSS with the same tokens. One tool less, but every spacing and state would be written by hand.

## Consequences

- Tailwind and its Vite plugin are new development dependencies.
