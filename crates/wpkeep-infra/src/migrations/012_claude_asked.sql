-- What Claude asked for. Names are kept as they were, like in the audit log.
CREATE TABLE claude_asked (
    id INTEGER PRIMARY KEY,
    at TEXT NOT NULL,
    tool TEXT NOT NULL,
    site_names TEXT NOT NULL,
    was_answered INTEGER NOT NULL
) STRICT;
