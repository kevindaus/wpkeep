-- How sites are backed up. The row without a site is for all sites that have
-- none of their own.
CREATE TABLE backup_settings (
    site_id TEXT UNIQUE REFERENCES sites (id) ON DELETE CASCADE,
    settings TEXT NOT NULL,
    -- Empty for the usual folder.
    folder TEXT,
    -- A time that had passed before the schedule was chosen was not missed.
    scheduled_at TEXT NOT NULL
) STRICT;
