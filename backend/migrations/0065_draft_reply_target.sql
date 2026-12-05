-- A draft may quote one message in the same conversation. Hard deletion of
-- the target clears only the quote, retaining the user's draft text.
ALTER TABLE message_drafts ADD COLUMN IF NOT EXISTS reply_to_message_id uuid;

DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'message_drafts_reply_same_conversation_fk' AND conrelid = 'message_drafts'::regclass) THEN
        ALTER TABLE message_drafts ADD CONSTRAINT message_drafts_reply_same_conversation_fk
            FOREIGN KEY (reply_to_message_id, conversation_id)
            REFERENCES messages (id, conversation_id) ON DELETE SET NULL (reply_to_message_id);
    END IF;
END $$;
