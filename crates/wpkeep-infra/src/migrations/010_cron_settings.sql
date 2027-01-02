-- How often WPKeep has sites run their overdue tasks. The row without a site
-- is for all live sites that have none of their own.
CREATE TABLE cron_settings (
    site_id TEXT UNIQUE REFERENCES sites (id) ON DELETE CASCADE,
    settings TEXT NOT NULL
) STRICT;
