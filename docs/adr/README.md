# Architecture Decision Records

An ADR records one significant decision: what was decided, why, and what it costs. They answer "why is it like this?" months later, and they are how `CLAUDE.md` and `CONTRIBUTING.md` expect architectural changes to be proposed.

## When to write one

Write an ADR before or with a change that:

- alters the architecture rules in [ARCHITECTURE.md](../ARCHITECTURE.md) or adds infrastructure (a broker, a service, a new datastore);
- changes a security model, a protocol or a persistent data contract;
- chooses or replaces a core dependency;
- changes the licence or a policy that affects contributors.

Small implementation choices do not need one.

## Format

One Markdown file per decision, named `NNNN-short-title.md`, numbered in order and never renumbered. Use [0000-template.md](0000-template.md). An accepted ADR is not edited to change its meaning: write a new ADR that supersedes it and update the old one's status line.

Statuses: `Proposed`, `Accepted`, `Superseded by NNNN`, `Rejected`.

## Index

| ADR | Decision | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Accepted |
| [0002](0002-modular-monolith-with-layered-crates.md) | Modular monolith with layered crates | Accepted |
| [0003](0003-garage-for-object-storage.md) | Garage for object storage | Accepted |
| [0004](0004-server-side-sessions-in-http-only-cookies.md) | Server-side sessions in HttpOnly cookies | Accepted |
| [0005](0005-username-password-accounts-with-configurable-registration.md) | Username and password accounts, configurable registration, email deferred | Superseded by 0010 |
| [0006](0006-in-process-rate-limiting-behind-a-port.md) | In-process rate limiting behind a port | Superseded by 0011 |
| [0007](0007-apache-2-licence.md) | Apache-2.0 licence | Accepted |
| [0008](0008-explicit-database-migrations.md) | Explicit database migrations | Accepted |
| [0009](0009-single-instance-websocket-outbox-dispatch.md) | Single-instance WebSocket delivery from the PostgreSQL outbox | Accepted |
| [0010](0010-optional-email-password-recovery.md) | Optional email-based password recovery; verification deferred | Accepted |
| [0011](0011-postgresql-shared-auth-rate-limits.md) | PostgreSQL-shared authentication rate limits | Accepted |
| [0012](0012-email-verification.md) | Email verification gates account recovery | Accepted |
| [0013](0013-totp-two-step-verification.md) | Optional TOTP two-step verification | Accepted |
| [0014](0014-multi-instance-realtime-through-postgresql.md) | Multi-instance realtime through PostgreSQL | Accepted |
| [0015](0015-message-search-with-pg-trgm.md) | Message search with PostgreSQL trigram indexes | Accepted |
| [0016](0016-incoming-webhooks-and-webhook-authored-messages.md) | Incoming webhooks and webhook-authored messages | Accepted |
| [0017](0017-security-headers-and-content-security-policy.md) | Security headers and Content Security Policy | Accepted |
| [0018](0018-threads.md) | Channel message threads | Accepted |
| [0019](0019-document-previews.md) | Text and PDF attachment previews | Accepted |
| [0020](0020-outgoing-webhooks.md) | Outgoing webhooks | Accepted |
| [0021](0021-webhook-mentions-and-moderation.md) | Webhook mentions and moderation history | Accepted |
| [0022](0022-split-the-community-repository-port.md) | Split the community repository port by area | Accepted |
| [0023](0023-split-the-message-repository-port.md) | Split the message repository port by area | Accepted |

ADRs 0001 to 0008 were written on 2026-11-14, after the decisions had been made in earlier work; their dates reflect when they were recorded, not when the choice was first discussed.
