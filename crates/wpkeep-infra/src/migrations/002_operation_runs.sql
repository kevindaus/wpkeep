-- The audit log. It has no reference to `sites`, because it is kept after a
-- site is removed.
CREATE TABLE operation_runs (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL,
    site_name TEXT NOT NULL,
    operation TEXT NOT NULL,
    adapter TEXT,
    state TEXT NOT NULL,
    error TEXT,
    started_at TEXT NOT NULL,
    ended_at TEXT
) STRICT;

CREATE INDEX operation_runs_by_time ON operation_runs (started_at);
