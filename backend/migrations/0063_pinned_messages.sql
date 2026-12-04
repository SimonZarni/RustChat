-- Pins refer to messages in the same conversation. Deleting a message or its
-- conversation removes the pin; deleting its author preserves the pin.
CREATE TABLE IF NOT EXISTS pinned_messages (
    conversation_id uuid NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    message_id uuid NOT NULL,
    pinned_by uuid REFERENCES users(id) ON DELETE SET NULL,
    pinned_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (conversation_id, message_id),
    FOREIGN KEY (message_id, conversation_id)
        REFERENCES messages(id, conversation_id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS pinned_messages_order_idx
    ON pinned_messages (conversation_id, pinned_at DESC, message_id DESC);
