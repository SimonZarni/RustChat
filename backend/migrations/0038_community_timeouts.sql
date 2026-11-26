CREATE TABLE community_timeouts (
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    target_rank integer NOT NULL,
    PRIMARY KEY (community_id, user_id),
    CHECK (expires_at > created_at)
);
