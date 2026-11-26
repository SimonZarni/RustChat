ALTER TABLE community_channels ADD COLUMN slow_mode_seconds integer NOT NULL DEFAULT 0 CHECK (slow_mode_seconds BETWEEN 0 AND 21600);

CREATE TABLE channel_slow_mode_sends (
    channel_id uuid NOT NULL REFERENCES community_channels(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    last_sent_at timestamptz NOT NULL,
    PRIMARY KEY (channel_id, user_id)
);
