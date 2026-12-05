-- Empty rows are revision tombstones, preventing stale clients from reviving cleared drafts.
CREATE TABLE IF NOT EXISTS message_drafts (
    conversation_id uuid NOT NULL,
    user_id uuid NOT NULL,
    thread_root_id uuid,
    content text NOT NULL CHECK (char_length(content) <= 4000 AND octet_length(content) <= 16000),
    revision bigint NOT NULL CHECK (revision > 0),
    operation_id uuid NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (conversation_id, user_id) REFERENCES conversation_members(conversation_id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (thread_root_id, conversation_id) REFERENCES messages(id, conversation_id) ON DELETE CASCADE,
    UNIQUE NULLS NOT DISTINCT (conversation_id, user_id, thread_root_id)
);
