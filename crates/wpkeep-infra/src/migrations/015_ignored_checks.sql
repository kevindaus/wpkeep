-- Findings about a site's health that the user doesn't want to see as open.
CREATE TABLE ignored_checks (
    site_id TEXT NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    PRIMARY KEY (site_id, name)
) STRICT;
