-- What WPKeep replaced or deleted on a site. The content is in a file of its
-- own with the same ID, encrypted with the site's key.
CREATE TABLE old_files (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    -- Below the site's folder.
    path TEXT NOT NULL,
    change TEXT NOT NULL,
    kept_at TEXT NOT NULL,
    -- How many files, folders and links.
    entries INTEGER NOT NULL,
    -- Of the files, before encryption.
    size INTEGER NOT NULL
) STRICT;

CREATE INDEX old_files_by_site ON old_files (site_id, kept_at);

-- Files with a temporary name on a site. A row that stays shows that the
-- connection was cut, so the next change cleans up.
CREATE TABLE unfinished_files (
    site_id TEXT NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    temporary TEXT NOT NULL,
    belongs_at TEXT,
    PRIMARY KEY (site_id, temporary)
) STRICT;
