CREATE TABLE voice_call_invitations (
    id uuid PRIMARY KEY,
    conversation_id uuid NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    caller_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    ended_at timestamptz,
    CHECK (expires_at > created_at)
);

CREATE UNIQUE INDEX voice_call_one_open_per_conversation
    ON voice_call_invitations (conversation_id) WHERE ended_at IS NULL;

CREATE TABLE voice_call_recipients (
    call_id uuid NOT NULL REFERENCES voice_call_invitations(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    response text NOT NULL DEFAULT 'pending' CHECK (response IN ('pending', 'accepted', 'declined', 'dismissed')),
    responded_at timestamptz,
    PRIMARY KEY (call_id, user_id)
);
CREATE INDEX voice_call_recipients_user_idx ON voice_call_recipients (user_id, call_id);
