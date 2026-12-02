ALTER TABLE communities ADD COLUMN join_limit integer NOT NULL DEFAULT 0 CHECK (join_limit BETWEEN 0 AND 600);
ALTER TABLE communities ADD COLUMN join_pause_seconds integer NOT NULL DEFAULT 300 CHECK (join_pause_seconds BETWEEN 60 AND 86400);
ALTER TABLE communities ADD COLUMN joins_paused_until timestamptz;

CREATE TABLE community_join_attempts (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    joined_at timestamptz NOT NULL
);
CREATE INDEX community_join_attempts_window_idx ON community_join_attempts (community_id, joined_at);
