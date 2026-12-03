# 0020. Outgoing webhooks

- **Status:** Accepted
- **Date:** 2026-12-03

Community administrators can subscribe to `message.created` and `member.joined`. Events contain identifiers, not message content. Enqueueing occurs in the same database transaction as the source change. A per-webhook queue is limited to 10,000 pending events; excess events are counted and shown to managers. Each community can create up to ten integrations.

Only HTTPS endpoints are accepted. Destinations are encrypted using an instance key outside the database. The per-webhook signing secret is derived using HMAC-SHA256 and shown once. Retries are claimed with a PostgreSQL lease across instances; receivers must deduplicate delivery IDs. Every attempt resolves DNS, rejects any private or reserved address, pins the validated addresses, disables proxies and redirects, validates TLS and uses short timeouts. Requests are not permitted to private self-hosted targets. Failed attempts retry four times, then remain in delivery history. Pending entries expire after seven days; completed entries expire after 30 days. A request already in flight may still complete when an integration is paused or deleted.

A separate signed webhook queue was chosen over the realtime outbox because network delivery has different retry and retention requirements. Full message bodies were rejected to avoid granting a community-wide integration access to private-channel content. A database-only signing secret was rejected because a database leak would permit impersonating the server. Use the same key across replicas, and back it up separately: changing or losing it makes existing destinations and secrets unusable, so integrations must be recreated.
