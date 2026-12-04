CREATE TABLE IF NOT EXISTS private_spam_hashes (
  actor_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  content_hash bytea NOT NULL CHECK(octet_length(content_hash)=32),
  observed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
  PRIMARY KEY(actor_id,message_id,content_hash)
);
CREATE INDEX IF NOT EXISTS private_spam_lookup_idx ON private_spam_hashes(actor_id,content_hash,observed_at DESC);
CREATE INDEX IF NOT EXISTS private_spam_expiry_idx ON private_spam_hashes(observed_at);
