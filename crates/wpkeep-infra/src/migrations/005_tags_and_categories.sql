-- How the user sorts their sites. WPKeep itself gives these no meaning.
ALTER TABLE sites ADD COLUMN category TEXT;

CREATE TABLE site_tags (
    site_id TEXT NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    PRIMARY KEY (site_id, tag)
) STRICT, WITHOUT ROWID;
