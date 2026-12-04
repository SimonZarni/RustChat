# ADR 0018: Channel message threads

Status: Accepted

Implementation status: implemented for community text channels, direct messages and groups: schema and transactional counters, the thread API, realtime hints, follow and unread tracking, `thread_reply` notifications, search results that name their thread root, and the web interface (a side panel, reply summaries with unread counts, and opening a thread from search or the inbox).

## Context

Community discussions need a side conversation attached to a message without moving the replies into the channel timeline. The existing quoted reply remains a separate feature. Channel membership, permissions, sequence numbers, delivery and notification rules continue to apply.

## Decision

Threads are supported in community text channels, direct conversations and group conversations. A thread is identified by a top-level root message; thread replies refer to that root within the same conversation, share the channel sequence and idempotency space, and appear in the top-level history only when the sender selects also send to channel. The same message is used in both views. Replies cannot themselves be roots. The service and repository enforce the root and channel checks; a composite foreign key prevents cross-conversation references.

Root rows store a reply count and last-reply timestamp. Mutations update these fields in the same transaction as inserting or deleting a reply, avoiding aggregate work on every channel history read. Soft-deleting a root leaves a tombstone and its thread accessible. A hard delete of a root with replies is restricted, rather than cascading or silently detaching those replies.

Thread reads are tracked independently per user and root. The root author, reply authors and mentioned members automatically follow a thread; users can follow or unfollow manually; an explicit unfollow persists across later replies and mentions. A paginated inbox lists followed threads, unread first, with current conversation and channel access checks. Only the root author, previous participants and explicitly mentioned members are eligible for thread-reply notifications, subject to channel permissions, blocks and notification preferences. Webhook posts do not create thread replies or thread notifications; explicit non-thread webhook mentions are described in ADR 0021. Search continues to enforce channel access and identifies the root of a thread result.

Thread messages use the existing outbox, WebSocket and conversation sequence. Additive thread fields and root-summary updates let current clients update the channel without creating a second delivery protocol. Thread reads never advance the channel read cursor. Authorization is checked against the parent conversation on every operation; knowing a root identifier does not grant access.

## Alternatives and consequences

A separate conversation per thread would require duplicated membership and permissions, additional realtime subscriptions and a separate sequence. Client-side grouping cannot provide consistent pagination, unread state or authorization. Both were rejected.

Bot accounts posting into threads remain deferred. Existing clients that ignore additive fields do not gain a thread interface; upgrading clients and servers together is recommended.
