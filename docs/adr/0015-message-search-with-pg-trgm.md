# 0015. Message search with PostgreSQL trigram indexes

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

Members need to find messages they can already read. Search must apply exactly the same access rules as message history (conversation membership, channel read permission, blocks, deleted messages) and must work for self-hosters without running another service. Messages are plain text, so no attachment or file-content indexing is needed.

## Decision

Search runs inside PostgreSQL. `GET /api/v1/search/messages` matches a case-insensitive substring (`ILIKE`, with `%`, `_` and `\` escaped) and is served by a partial GIN index using `pg_trgm` (`messages_content_trgm_idx`, only rows with `deleted_at IS NULL`). Queries are 2 to 100 characters, results are cursor-paged (1 to 50 per page) and may be filtered by conversation, sender and date range. The access predicate is shared with history so search cannot reveal anything history would not.

Migration `0044_message_search.sql` creates the extension and index when the migration role may do so and otherwise leaves the schema unchanged, because `CREATE EXTENSION` needs elevated privilege and the deployment migrator role is deliberately restricted. `deployment/postgres-init.sh` creates `pg_trgm` as the superuser on new databases, existing deployments run `CREATE EXTENSION pg_trgm;` once as an administrator and re-run `migrate`, and the server logs a warning at startup when the index is missing. Search still works without the index but is slow on large tables.

## Alternatives considered

- **PostgreSQL full-text search (`tsvector`):** stems words and ranks well, but misses partial words, usernames, URLs and non-space-delimited languages, which people expect from "find this text".
- **A separate search engine (Meilisearch, OpenSearch):** better ranking, but another service to run, secure and keep consistent with edits, deletions and permission changes. CLAUDE.md asks us not to add brokers or services without a demonstrated need.
- **Client-side search over loaded history:** cannot see unloaded messages.

## Consequences

- Search needs no new service and respects permission changes immediately.
- Results are ordered by recency, not relevance.
- Trigram indexes add write cost and disk use on `messages`; very short queries are refused for that reason.
- Message content is plain text on the server, so this does not conflict with a future end-to-end encrypted mode only if that mode is excluded from search (see SECURITY.md section 10).
- Revisit if message volume makes the index too costly, or if ranking or multilingual stemming become requirements.
