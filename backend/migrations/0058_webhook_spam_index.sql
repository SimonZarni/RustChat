-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS messages_webhook_spam_idx ON messages(webhook_id, spam_content_hash, created_at DESC) WHERE webhook_id IS NOT NULL AND spam_content_hash IS NOT NULL;
