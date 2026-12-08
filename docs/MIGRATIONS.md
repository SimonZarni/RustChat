# RustChat Migration Strategy

## 1. Status

There are 69 migrations. The first fifty-four are: `0001_identity.sql` (users and sessions), `0002_conversations.sql` (conversations and members), `0003_messages.sql` (messages, sequences and outbox events), `0004_communities.sql` (communities, channels, roles, overrides and invites), `0005_message_edits.sql` (message edit/delete timestamps), `0006_outbox_event_revisions.sql` (allowing repeated message updates at one sequence), `0007_community_audit.sql` (administrative audit events), `0008_user_profiles.sql` (display names and bios), `0009_read_cursors.sql` (member-scoped durable read positions), `0010_message_reactions.sql` (member-scoped emoji reactions), `0011_delivery_cursors.sql` (member-scoped delivery acknowledgements), `0012_message_replies.sql` (conversation-scoped reply references), `0013_message_mentions.sql` (member-scoped message mentions), `0014_channel_categories.sql` (community channel categories and channel assignment), `0015_profile_privacy.sql` (profile discoverability and visibility controls), `0016_account_lifecycle.sql` (deactivation state and retained deletion tombstones), `0017_presence_privacy.sql` (user-configurable online-status visibility), `0018_account_recovery.sql` (optional recovery email and single-use account recovery token storage; email verification is added by `0022`), `0019_shared_rate_limits.sql` (hashed, expiring authentication rate-limit keys shared through PostgreSQL), `0020_instance_administration.sql` (account suspension state and instance-admin audit events), `0021_session_lifecycle.sql` (session activity, token rotation and its grace period), `0022_email_verification.sql` (verified recovery addresses and token purposes), `0023_mfa.sql` (encrypted TOTP secrets, recovery codes and login challenges), `0024_multi_instance_realtime.sql` (outbox leases and shared presence), `0025_group_names.sql` (optional group names), and `0026_message_attachments.sql` (attachment metadata and message associations), `0027_social_graph.sql` (friend requests, friendships and blocks), `0028_attachment_cleanup_claim.sql` (a claim state so expired uploads are cleaned up exactly once), `0029_notifications.sql` (the persistent notification inbox), `0030_conversation_notification_preferences.sql` (per-conversation message, mention and mute settings), `0031_notification_dnd_schedules.sql` (quiet hours), `0032_community_event_notifications.sql` (community event notifications), `0033_community_notification_preferences.sql` (per-community event toggles), `0034_web_push_subscriptions.sql` (owner-scoped push subscriptions), `0035_livekit_voice_channels.sql` (voice channel type), `0036_community_reports.sql` (member reports), `0037_community_bans.sql` (bans), `0038_community_timeouts.sql` (timeouts), `0039_channel_slow_mode.sql` (slow mode), `0040_voice_call_invitations.sql` (call invitations and recipients), `0041_missed_call_notifications.sql` (missed-call notifications), `0042_voice_call_audio_lifecycle.sql` (connected-call times and participants from LiveKit webhooks, and an index for paging call history), `0043_conversation_last_message_at.sql` (the activity time the conversation list orders by) `0044_message_search.sql` (the `pg_trgm` trigram index for message search; it tolerates a database role that cannot create extensions, see DATABASE.md) and `0045_incoming_webhooks.sql` (webhook table and webhook-authored messages; it makes `messages.sender_id` nullable, a change older server versions do not expect, so deploy the new server before any webhook is created) and `0046_threads.sql` (thread columns on `messages`, the `thread_reads` table and the `thread_reply` notification kind; it is additive, existing messages are all top-level, and the new server is needed before any client sends `thread_root_id`). `0047_thread_follow.sql` adds a boolean to preserve explicit follow choices. `0048_thread_channel_posts.sql` adds the shared timeline flag and index for thread replies. `0049_community_spam_controls.sql` adds community spam policy, message digests and an index. `0050_spam_edit_history.sql` adds short-lived edit fingerprints and lookup/expiry indexes. `0051_report_queue_indexes.sql` adds partial indexes for paginated open and resolved report queues. `0052_community_join_controls.sql` adds default-disabled join controls and a rolling-window index. `0053_community_ban_paging.sql` indexes cursor-based ban review. `0054_community_timeout_paging.sql` indexes cursor-based timeout review. Apply pending migrations before starting the updated server. This document fixes the conventions that migrations follow. It complements [DATABASE.md](DATABASE.md) section 10.

### Later migrations

Migration `0055_report_evidence.sql` adds nullable report snapshots and a partial cleanup index without backfilling older reports. Deploy the migration before the updated server. A rollback to older code leaves evidence columns in place; restoring or deleting backups follows the operator's separate backup retention policy.

Migration `0056_outgoing_webhooks.sql` adds integration and delivery tables and transactional message/member triggers. Apply before starting the new server. Roll back by deploying compatible older code and a corrective migration; deleting the tables loses queued events and integration configuration.

Migration `0057_moderation_history.sql` adds short-lived private duplicate-hash storage. Migrations 0058–0062 build indexes on existing tables concurrently, one per non-transactional migration. If a concurrent build is interrupted, check for and drop its invalid index before retrying; SQLx migration bookkeeping may need operator repair. Apply all migrations before running the updated backend; rollback requires a corrective migration.

Migration `0063_pinned_messages.sql` adds the pin table and ordering index without rewriting existing messages. Apply it before starting an updated backend; rolling back the application leaves the table in place until an operator explicitly removes it.

Migration `0064_synced_drafts.sql` adds private draft storage and must be applied before starting the updated backend. Drafts and tombstones are removed when conversation membership is removed.

Migration `0065_draft_reply_target.sql` adds a same-conversation quote target to drafts. Hard deletion of the referenced message clears the target while preserving draft text.

Migration `0066_channel_override_revision.sql` adds a non-negative revision to existing channel overrides. Apply it before starting the updated backend. Older clients can still write without a precondition; newer web clients require the updated backend.

Migration `0067_member_notes.sql` adds the `community_member_notes` table. Apply it before starting the updated backend. The updated web client needs the updated backend for notes and the moderation member search.

Migration `0068_escalation_suggestions.sql` adds the `community_escalation_settings` table. Apply it before starting the updated backend. No community has suggestions enabled after migrating.

Migration `0069_draft_attachments.sql` adds two columns to `message_attachments`. It also gives already-stored unsent files 24 hours before they are removed: until now they were kept indefinitely and counted against their owner's quota. They are not shown as drafts.

## 2. Tooling

- SQLx migrations, stored in `backend/migrations/` as forward-only SQL files named `NNNN_description.sql`. Rollback is by restoring a backup or shipping a corrective forward migration; the exact policy is recorded per risky migration.
- Migrations are embedded in the server binary and run explicitly with `rustchat-server migrate` (idempotent). The server does not migrate on startup, so a deploy decides when the schema changes.
- The deployment Compose setup uses a least-privilege runtime role and a separate migration role with DDL rights. Local development uses one role for both to keep setup simple.

## 3. Rules

1. Never edit a migration that has been applied anywhere outside a developer machine. Add a new one.
2. Use expand/contract for breaking schema changes so old and new application versions can overlap: add nullable/new structures, deploy, backfill, then remove old structures in a later release.
3. Keep migrations short. Run large backfills as separate, resumable, batched jobs.
4. Create indexes on large tables with `CREATE INDEX CONCURRENTLY` in a migration that does not run in a transaction.
5. Add constraints that express real invariants (foreign keys, `CHECK`, unique keys such as sender + client message ID).
6. Document operationally risky migrations and their rollback limits in the PR.

## 4. Testing

- CI applies all migrations to an empty PostgreSQL database: every `sqlx::test` creates a fresh database and runs the full migration set.
- CI (once at least one released schema exists) also upgrades a database created from the previous release.
- Integration tests run against real PostgreSQL, not mocks.

## 5. Open items

- PostgreSQL 17 and 18 are supported (the two newest majors); CI runs the backend suite and the backup check on both, and the Compose files default to 18. Drop the oldest major only after announcing it and when a feature needs the newer one.
