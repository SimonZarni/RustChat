-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS community_audit_moderation_actor_idx ON community_audit_log(community_id, actor_id, created_at DESC, id DESC) WHERE event_type='spam.message_blocked';
