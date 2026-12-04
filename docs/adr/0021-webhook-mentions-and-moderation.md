# 0021. Explicit webhook mentions and moderation history

- **Status:** Accepted
- **Date:** 2026-12-03

Incoming webhook secrets can be rotated by channel managers. Rotation changes the digest atomically, revokes the old secret and records an audit event. Webhook messages mention nobody unless the caller explicitly supplies up to 20 recipient UUIDs in `allowed_mentions`; only named users who can currently read the channel are resolved. This preserves old behavior and limits accidental mass notifications. Channel mention and per-webhook duplicate settings apply, while ordinary notification preferences and DND apply to delivery. Webhooks have no user identity to block; blocking a creator does not block the webhook.

A manage-members-only, cursor-paged history joins report metadata, moderation actions and spam-block summaries without returning private message content. Message reports can be attributed to an author while their message row exists. Private duplicate detection is separately configured, defaults off and uses one-minute SHA-256 hashes across DMs and groups, including edits and retries. These hashes are sensitive and backups have separate retention; no private text is copied to moderator audit logs. Shared user-row locking serializes checks across instances.
