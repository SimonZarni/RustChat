CREATE INDEX community_reports_open_cursor_idx ON community_reports (community_id, created_at, id) WHERE resolved_at IS NULL;
CREATE INDEX community_reports_resolved_cursor_idx ON community_reports (community_id, created_at, id) WHERE resolved_at IS NOT NULL;
