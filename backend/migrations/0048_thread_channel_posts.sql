ALTER TABLE messages ADD COLUMN also_in_channel boolean NOT NULL DEFAULT false;
ALTER TABLE messages ADD CONSTRAINT messages_channel_post_is_thread CHECK (NOT also_in_channel OR thread_root_id IS NOT NULL);
CREATE INDEX messages_channel_timeline_idx ON messages (conversation_id, sequence DESC) WHERE thread_root_id IS NULL OR also_in_channel;
