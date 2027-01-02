-- What WPKeep updates by itself. The row without a site is for all sites that
-- have none of their own.
CREATE TABLE update_settings (
    site_id TEXT UNIQUE REFERENCES sites (id) ON DELETE CASCADE,
    settings TEXT NOT NULL,
    -- A time that had passed before the schedule was chosen was not missed.
    scheduled_at TEXT NOT NULL
) STRICT;

-- The sites that the user agreed to. No other site is updated by itself.
CREATE TABLE updated_sites (
    site_id TEXT PRIMARY KEY REFERENCES sites (id) ON DELETE CASCADE,
    added_at TEXT NOT NULL,
    -- Why WPKeep waits for the user to look at the site.
    stopped TEXT
) STRICT;

CREATE TABLE update_runs (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    by_schedule INTEGER NOT NULL,
    started_at TEXT NOT NULL,
    -- Empty while it runs.
    ended_at TEXT,
    -- It changed nothing, so the schedule may try again.
    has_failed INTEGER NOT NULL,
    is_empty INTEGER NOT NULL,
    run TEXT NOT NULL
) STRICT;
CREATE INDEX update_runs_by_site ON update_runs (site_id, started_at);
