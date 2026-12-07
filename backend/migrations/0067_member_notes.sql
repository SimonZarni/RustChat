-- Private moderator notes about a community member. Never shown to the subject.
CREATE TABLE community_member_notes (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    subject_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    author_id uuid REFERENCES users(id) ON DELETE SET NULL,
    body text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 2000),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (author_id IS DISTINCT FROM subject_id)
);
CREATE INDEX community_member_notes_subject_idx
    ON community_member_notes (community_id, subject_id, created_at DESC, id DESC);
