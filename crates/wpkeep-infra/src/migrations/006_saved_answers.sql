-- The last answer to some reads, so that sites can be searched by it. Not
-- encrypted, because it holds no secret.
CREATE TABLE saved_answers (
    site_id TEXT NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    operation TEXT NOT NULL,
    answer TEXT NOT NULL,
    read_at TEXT NOT NULL,
    PRIMARY KEY (site_id, operation)
) STRICT;
