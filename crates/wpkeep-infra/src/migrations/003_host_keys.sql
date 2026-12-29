-- The SSH servers that the user recognized. These are public keys. They have
-- no reference to `sites`, because sites on one server share them.
CREATE TABLE host_keys (
    host TEXT NOT NULL,
    port INTEGER NOT NULL,
    algorithm TEXT NOT NULL,
    key BLOB NOT NULL,
    fingerprint TEXT NOT NULL,
    accepted_at TEXT NOT NULL,
    PRIMARY KEY (host, port)
) STRICT;
