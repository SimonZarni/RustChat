-- Forum channels. A post is a top-level message with a title; its replies are
-- the message's thread.
ALTER TABLE community_channels DROP CONSTRAINT community_channels_channel_type_check;
ALTER TABLE community_channels ADD CONSTRAINT community_channels_channel_type_check
    CHECK (channel_type IN ('text', 'voice', 'forum'));

CREATE TABLE forum_posts (
    message_id uuid PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    conversation_id uuid NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 120),
    created_at timestamptz NOT NULL,
    -- When the post was made or last replied to.
    last_activity_at timestamptz NOT NULL,
    closed_at timestamptz,
    closed_by uuid REFERENCES users(id) ON DELETE SET NULL
);
CREATE INDEX forum_posts_activity_idx
    ON forum_posts (conversation_id, last_activity_at DESC, message_id DESC);
CREATE INDEX forum_posts_created_idx
    ON forum_posts (conversation_id, created_at DESC, message_id DESC);
