-- A moderator's block on a member's camera and screen sharing in one voice
-- channel. It lasts until a moderator lifts it, across leaving and rejoining.
CREATE TABLE voice_video_restrictions (
    channel_id uuid NOT NULL REFERENCES community_channels(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL,
    PRIMARY KEY (channel_id, user_id)
);
