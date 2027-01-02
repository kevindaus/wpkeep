-- Whether Claude may use WPKeep, and for which sites. Without a row, it may
-- not.
CREATE TABLE claude_access (
    only_row INTEGER PRIMARY KEY CHECK (only_row = 1),
    is_on INTEGER NOT NULL CHECK (is_on IN (0, 1))
) STRICT;

CREATE TABLE claude_sites (
    site_id TEXT PRIMARY KEY REFERENCES sites (id) ON DELETE CASCADE
) STRICT;
