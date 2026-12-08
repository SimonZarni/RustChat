-- Files attached to an unsent message follow their owner to other devices.
-- `draft` marks uploads that belong to a composer (one per conversation or thread).
ALTER TABLE message_attachments
    ADD COLUMN draft boolean NOT NULL DEFAULT false,
    ADD COLUMN thread_root_id uuid;

-- Unsent files that finished uploading were never expired before. Give the ones
-- already stored a full period instead of removing them as soon as this runs.
UPDATE message_attachments SET expires_at = now() + interval '24 hours'
    WHERE state = 'ready' AND message_id IS NULL;

CREATE INDEX message_attachments_unsent_idx
    ON message_attachments (owner_id, conversation_id, created_at)
    WHERE message_id IS NULL;
