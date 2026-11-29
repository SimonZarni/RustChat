-- Incoming webhooks: an external system posts into one community text channel
-- by calling a secret URL. The secret is stored only as a SHA-256 digest.
CREATE TABLE channel_webhooks (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    channel_id uuid NOT NULL REFERENCES community_channels(id) ON DELETE CASCADE,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    token_digest bytea NOT NULL CHECK (octet_length(token_digest) = 32),
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL,
    last_used_at timestamptz
);
CREATE INDEX channel_webhooks_channel_idx ON channel_webhooks (channel_id, created_at, id);

-- A message is written either by a user or by a webhook, never both. A webhook
-- message keeps the webhook's name as it was when posted, so it stays readable
-- after the webhook is deleted.
ALTER TABLE messages
    ALTER COLUMN sender_id DROP NOT NULL,
    ADD COLUMN webhook_id uuid REFERENCES channel_webhooks(id) ON DELETE SET NULL,
    ADD COLUMN webhook_name text CHECK (webhook_name IS NULL OR char_length(webhook_name) BETWEEN 1 AND 80),
    ADD CONSTRAINT messages_author_shape CHECK (
        (sender_id IS NOT NULL AND webhook_name IS NULL)
        OR (sender_id IS NULL AND webhook_name IS NOT NULL)
    );
