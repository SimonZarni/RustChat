-- Time of the newest message ever sent in a conversation. The conversation list
-- orders by COALESCE(last_message_at, created_at), so activity ordering is a
-- single indexed column instead of a join over messages. Deleting a message does
-- not rewind it, so a deletion never reorders the list.
ALTER TABLE conversations ADD COLUMN last_message_at timestamptz;

UPDATE conversations c
SET last_message_at = latest.at
FROM (
    SELECT conversation_id, max(created_at) AS at
    FROM messages
    GROUP BY conversation_id
) latest
WHERE latest.conversation_id = c.id;
