-- The private key that WPKeep sets up on servers. Encrypted like a credential,
-- with a vault key of its own, because it belongs to no site.
CREATE TABLE own_key (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    nonce BLOB NOT NULL,
    value BLOB NOT NULL
) STRICT;
