-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS community_audit_moderation_removed_idx ON community_audit_log(community_id, (details->>'removed_user_id'), created_at DESC, id DESC) WHERE event_type='member.removed';
