-- Short-lived hashes of accepted edits. No message text is stored here.
CREATE TABLE community_spam_edit_history (
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    actor_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    content_hash bytea NOT NULL CHECK (octet_length(content_hash) = 32),
    observed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (community_id, actor_id, message_id, content_hash)
);
CREATE INDEX community_spam_edit_lookup_idx ON community_spam_edit_history (community_id, actor_id, content_hash, observed_at DESC);
CREATE INDEX community_spam_edit_expiry_idx ON community_spam_edit_history (observed_at);
