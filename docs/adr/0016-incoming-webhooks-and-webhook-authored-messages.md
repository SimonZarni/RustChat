# 0016. Incoming webhooks and webhook-authored messages

- **Status:** Accepted
- **Date:** 2026-11-29

This historical decision is amended by [ADR 0021](0021-webhook-mentions-and-moderation.md): incoming URL rotation and explicit allowlisted mentions are now supported.

## Context

Teams want alerts and automation to post into a channel. Every message so far has a `sender_id` that references a user, and many rules (blocks, mentions, edit ownership, read state, search) assume a person wrote it. Webhooks are called by other systems, not browsers, so the cookie and `Origin` protections do not apply. The server must not fetch arbitrary URLs (CLAUDE.md names SSRF as a risk), and secrets must not be stored in a recoverable form.

## Decision

- A webhook belongs to one community text channel and is created by a member with the manage-channels permission. Its URL is `/api/v1/webhooks/{id}/{secret}`; the 256-bit secret is returned once and only its SHA-256 digest is stored.
- A webhook message is a normal message whose author is the webhook, not a user. `messages.sender_id` becomes nullable, `webhook_name` snapshots the name, and a check constraint allows exactly one of "member" or "webhook name". `webhook_id` points at the webhook and is cleared if it is deleted, so history survives deletion.
- Webhook messages never mention or notify, cannot be edited by an author, and can be deleted by moderators.
- Wrong, unknown and deleted webhooks all answer `404`. The per-webhook post budget is spent only after the secret is verified; failures count against the caller's network.
- This is inbound only. The server makes no outbound requests for webhooks.

## Alternatives considered

- **A hidden bot user per webhook:** keeps `sender_id` non-null, but pollutes member lists, usernames, presence and admin views, and needs exclusions everywhere a user is looked up.
- **Posting as the creating member:** impersonates a person, applies their blocks to the messages, and deletes the messages if their account is deleted.
- **Full bot accounts with API tokens first:** a larger design (identity, scopes, rotation) that incoming webhooks do not need. It can build on this later.
- **Outgoing webhooks together with this:** needs an SSRF-safe fetcher, retries and delivery status; deferred.

## Consequences

- Clients must accept a `null` sender. The web client does; third-party clients written against the old contract would not.
- Migration `0045` relaxes a column older server versions assume, so upgrade the server before creating webhooks.
- A leaked URL allows posting into that channel until it is deleted. There is no secret rotation yet (delete and recreate) and no per-webhook enable switch.
- Mentions from webhooks (for example paging an on-call member) are not supported. Revisit with bot accounts if that is needed.
