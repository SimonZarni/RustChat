-- `voice_call_invitations.ended_at` tracks the invitation (cancelled, declined by
-- everyone, or expired). It says nothing about the audio session, so call
-- duration is recorded separately from signed LiveKit room webhooks.
ALTER TABLE voice_call_invitations
    ADD COLUMN connected_at timestamptz,
    ADD COLUMN audio_ended_at timestamptz,
    ADD CONSTRAINT voice_call_audio_order
        CHECK (audio_ended_at IS NULL OR (connected_at IS NOT NULL AND audio_ended_at >= connected_at));

CREATE TABLE voice_call_participants (
    call_id uuid NOT NULL REFERENCES voice_call_invitations(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    joined_at timestamptz NOT NULL,
    left_at timestamptz,
    PRIMARY KEY (call_id, user_id),
    CHECK (left_at IS NULL OR left_at >= joined_at)
);

-- Supports keyset paging of a conversation's call history.
CREATE INDEX voice_call_history_idx
    ON voice_call_invitations (conversation_id, created_at DESC, id DESC);
