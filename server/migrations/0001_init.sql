-- Encrypted records. The server never sees their contents: only the id,
-- kind, update time (HLC string), tombstone flag, device and size.
CREATE TABLE records (
  id          TEXT PRIMARY KEY,
  kind        TEXT NOT NULL,
  updated_at  TEXT NOT NULL,     -- HLC; fixed-width hex, so string order = time order
  deleted     INTEGER NOT NULL DEFAULT 0,
  device_id   TEXT NOT NULL,
  nonce       TEXT NOT NULL,     -- base64
  ciphertext  TEXT NOT NULL,     -- base64
  seq         INTEGER NOT NULL   -- increases on every accepted write
);
CREATE INDEX idx_records_seq ON records(seq);

-- kdf_salt, kdf (Argon2id parameters), key_check (proves a passphrase is right).
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
