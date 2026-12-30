-- The secret behind the recovery code. Encrypted like `own_key`.
CREATE TABLE backup_key (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    -- Recognizes the code when the user enters it.
    code_id BLOB NOT NULL,
    nonce BLOB NOT NULL,
    value BLOB NOT NULL,
    -- Whether the user said that they saved the code.
    is_saved INTEGER NOT NULL
) STRICT;

-- One row per attempt. It has no reference to `sites`, because the files stay
-- when a site is removed.
CREATE TABLE site_backups (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL,
    site_name TEXT NOT NULL,
    started_by TEXT NOT NULL,
    scope TEXT NOT NULL,
    state TEXT NOT NULL,
    problem TEXT,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    file TEXT NOT NULL,
    size INTEGER NOT NULL,
    files INTEGER NOT NULL,
    content_size INTEGER NOT NULL,
    links INTEGER NOT NULL,
    changed_files INTEGER NOT NULL,
    wordpress_version TEXT,
    plugins INTEGER,
    is_kept INTEGER NOT NULL
) STRICT;

CREATE INDEX site_backups_by_site ON site_backups (site_id, started_at);
