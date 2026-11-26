CREATE TABLE community_reports (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    reporter_id uuid REFERENCES users(id) ON DELETE SET NULL,
    target_user_id uuid REFERENCES users(id) ON DELETE SET NULL,
    target_message_id uuid REFERENCES messages(id) ON DELETE SET NULL,
    target_kind text NOT NULL CHECK (target_kind IN ('user', 'message')),
    reason text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 1000),
    created_at timestamptz NOT NULL DEFAULT now(),
    resolved_at timestamptz,
    resolved_by uuid REFERENCES users(id) ON DELETE SET NULL,
    resolution text CHECK (resolution IS NULL OR char_length(resolution) BETWEEN 1 AND 1000),
    CHECK ((resolved_at IS NULL AND resolution IS NULL) OR (resolved_at IS NOT NULL AND resolution IS NOT NULL))
);
CREATE INDEX community_reports_queue_idx ON community_reports (community_id, created_at DESC, id DESC);
