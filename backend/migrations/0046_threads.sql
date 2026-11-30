-- Thread replies share the channel's message sequence and remain attached to
-- their root even if that root is soft-deleted. Hard deletion is restricted.
ALTER TABLE messages
    ADD COLUMN thread_root_id uuid,
    ADD COLUMN thread_reply_count bigint NOT NULL DEFAULT 0 CHECK (thread_reply_count >= 0),
    ADD COLUMN thread_last_reply_at timestamptz,
    ADD CONSTRAINT messages_thread_not_self CHECK (thread_root_id IS NULL OR thread_root_id <> id),
    ADD CONSTRAINT messages_thread_root_same_conversation_fk
        FOREIGN KEY (thread_root_id, conversation_id)
        REFERENCES messages (id, conversation_id) ON DELETE RESTRICT;

CREATE INDEX messages_thread_sequence_idx
    ON messages (conversation_id, thread_root_id, sequence DESC)
    WHERE thread_root_id IS NOT NULL;
CREATE INDEX messages_top_level_sequence_idx
    ON messages (conversation_id, sequence DESC)
    WHERE thread_root_id IS NULL;

CREATE TABLE thread_reads (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    thread_root_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    last_read_sequence bigint NOT NULL DEFAULT 0 CHECK (last_read_sequence >= 0),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, thread_root_id)
);

ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check;
ALTER TABLE notifications ADD CONSTRAINT notifications_kind_check
    CHECK (kind IN ('direct_message','mention','friend_request','community_event','missed_call','thread_reply'));
ALTER TABLE notifications DROP CONSTRAINT notifications_source_shape;
ALTER TABLE notifications ADD CONSTRAINT notifications_source_shape CHECK (
    (kind = 'friend_request' AND conversation_id IS NULL AND message_id IS NULL AND community_id IS NULL AND event_type IS NULL)
    OR (kind IN ('direct_message','mention','thread_reply') AND conversation_id IS NOT NULL AND message_id IS NOT NULL AND community_id IS NULL AND event_type IS NULL)
    OR (kind = 'missed_call' AND conversation_id IS NOT NULL AND message_id IS NULL AND community_id IS NULL AND event_type IS NULL)
    OR (kind = 'community_event' AND conversation_id IS NULL AND message_id IS NULL AND community_id IS NOT NULL AND event_type IN ('member_joined','member_left','member_removed','channel_created','channel_updated','channel_deleted'))
);
