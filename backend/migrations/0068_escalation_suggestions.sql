-- Opt-in suggestions to time out members after repeated spam blocks. Nothing is
-- applied automatically; a community without a row has suggestions off.
CREATE TABLE community_escalation_settings (
    community_id uuid PRIMARY KEY REFERENCES communities(id) ON DELETE CASCADE,
    enabled boolean NOT NULL DEFAULT false,
    block_threshold integer NOT NULL DEFAULT 3 CHECK (block_threshold BETWEEN 2 AND 100),
    window_hours integer NOT NULL DEFAULT 24 CHECK (window_hours BETWEEN 1 AND 720),
    timeout_minutes integer NOT NULL DEFAULT 60 CHECK (timeout_minutes BETWEEN 1 AND 40320)
);
