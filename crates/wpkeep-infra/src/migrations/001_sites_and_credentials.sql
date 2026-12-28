CREATE TABLE sites (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    environment TEXT NOT NULL,
    linked_site TEXT REFERENCES sites (id) ON DELETE SET NULL,
    identity TEXT,
    adapter_order TEXT NOT NULL,
    policy TEXT NOT NULL,
    paused INTEGER NOT NULL
) STRICT;

-- Holds no secret, only a reference to one.
CREATE TABLE profiles (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    credential TEXT,
    settings TEXT NOT NULL,
    state TEXT NOT NULL,
    last_error TEXT,
    last_checked_at TEXT
) STRICT;

CREATE INDEX profiles_by_site ON profiles (site_id);

-- `value` is encrypted with the site's key, which is in the vault. The site,
-- reference and kind are bound to it, so a row moved elsewhere cannot be read.
CREATE TABLE credentials (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    nonce BLOB NOT NULL,
    value BLOB NOT NULL,
    created_at TEXT NOT NULL,
    replaced_at TEXT
) STRICT;

CREATE INDEX credentials_by_site ON credentials (site_id);

-- Used only where the operating system has no vault. Both tables are
-- encrypted with a key made from the user's passphrase.
CREATE TABLE passphrase (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    salt BLOB NOT NULL,
    memory_kib INTEGER NOT NULL,
    passes INTEGER NOT NULL,
    check_nonce BLOB NOT NULL,
    check_value BLOB NOT NULL
) STRICT;

CREATE TABLE passphrase_keys (
    site_id TEXT PRIMARY KEY,
    nonce BLOB NOT NULL,
    value BLOB NOT NULL
) STRICT;
