-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS community_reports_member_idx ON community_reports(community_id, target_user_id, created_at DESC, id DESC) WHERE target_user_id IS NOT NULL;
