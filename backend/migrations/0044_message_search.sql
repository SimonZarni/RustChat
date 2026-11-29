-- Message search is a case-insensitive substring match (ILIKE '%term%'), which
-- works for every language and for partial words. A trigram index (pg_trgm)
-- keeps it fast on large histories.
--
-- Search works without the index, just more slowly, so this migration must never
-- block an upgrade. Creating an extension needs privileges the restricted
-- migration role may not have: on a fresh install deployment/postgres-init.sh
-- creates pg_trgm as the database superuser; on an existing install an
-- administrator runs `CREATE EXTENSION IF NOT EXISTS pg_trgm;` once (see
-- docs/DEPLOYMENT.md) and the index is created by the next migration run, or
-- by hand with the statement below.
DO $$
BEGIN
    CREATE EXTENSION IF NOT EXISTS pg_trgm;
EXCEPTION WHEN insufficient_privilege THEN
    RAISE NOTICE 'pg_trgm was not created (insufficient privilege); message search will work without its index until an administrator creates the extension';
END
$$;

-- Deleted messages are never searchable, so they are not indexed.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pg_trgm') THEN
        CREATE INDEX IF NOT EXISTS messages_content_trgm_idx
            ON messages USING gin (content gin_trgm_ops)
            WHERE deleted_at IS NULL;
    END IF;
END
$$;
