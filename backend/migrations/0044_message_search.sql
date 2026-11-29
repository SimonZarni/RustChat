-- Message search is a case-insensitive substring match (ILIKE '%term%'), which
-- works for every language and for partial words. A trigram index keeps it fast;
-- pg_trgm is a trusted extension, so the database owner can create it.
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- Deleted messages are never searchable, so they are not indexed.
CREATE INDEX messages_content_trgm_idx
    ON messages USING gin (content gin_trgm_ops)
    WHERE deleted_at IS NULL;
