-- Snapshots expire 90 days after reporting. Existing reports have no snapshot.
ALTER TABLE community_reports ADD COLUMN IF NOT EXISTS evidence_channel_id uuid REFERENCES community_channels(id) ON DELETE SET NULL;
ALTER TABLE community_reports ADD COLUMN IF NOT EXISTS evidence_content text;
CREATE INDEX IF NOT EXISTS community_reports_evidence_expiry_idx ON community_reports (created_at, id) WHERE evidence_content IS NOT NULL;
