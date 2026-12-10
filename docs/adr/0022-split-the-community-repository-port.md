# 0022. Split the community repository port by area

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

`CommunityRepository` (`application/src/ports/communities.rs`) declares 65 methods covering communities, members, invites, channels, roles, bans, timeouts, reports, moderation tools and incoming webhooks. Its PostgreSQL implementation, `infrastructure/src/postgres/communities.rs`, is 1,813 lines, about 1,700 of them in one `impl` block.

Rust requires one `impl Trait for Type` block to live in one file. The other community files (the application service at about 1,000 lines and the HTTP handlers at about 1,550) can be split into several files without any design change. The repository cannot, unless the trait itself is divided.

The port has one consumer, `CommunityService`, which holds it as `Arc<dyn CommunityRepository>`, and one implementation, `PgCommunityRepository`. There are no test fakes for it.

## Decision

Divide the port into seven traits by area, and keep `CommunityRepository` as the name that combines them:

```rust
pub trait CommunityRepository:
    CommunityDirectory + CommunityMembership + CommunityChannels + CommunityRoles
    + CommunitySanctions + CommunityModeration + CommunityWebhooks
{
}

impl<T> CommunityRepository for T where
    T: CommunityDirectory + CommunityMembership + CommunityChannels + CommunityRoles
        + CommunitySanctions + CommunityModeration + CommunityWebhooks
{
}
```

Each sub-trait requires `Send + Sync`. `PgCommunityRepository` stays one type with one connection pool, and implements each trait in its own file.

| Trait | Methods | Implementation lines (approx.) |
|---|---|---|
| `CommunityDirectory` | `create`, `list_for_member`, `update_settings`, `transfer_ownership`, `delete_community` | 130 |
| `CommunityMembership` | `members`, `search_members`, `leave`, `remove_member`, `create_invite`, `list_invites`, `revoke_invite`, `revoke_invite_by_id`, `join`, `get_join_controls`, `set_join_controls` | 350 |
| `CommunityChannels` | `create_channel`, `update_channel`, `delete_channel`, `list_channels`, `can_join_voice`, `create_category`, `list_categories`, `update_category`, `delete_category`, `get_slow_mode`, `set_slow_mode` | 290 |
| `CommunityRoles` | `create_role`, `list_roles`, `update_role`, `delete_role`, `assign_role`, `remove_role`, `member_role_ids`, `channel_override`, `set_channel_override` | 190 |
| `CommunitySanctions` | `set_timeout`, `clear_timeout`, `list_timeouts`, `ban_member`, `list_bans`, `unban_member` | 220 |
| `CommunityModeration` | `create_report`, `list_reports`, `resolve_report`, `bulk_resolve_reports`, `moderation_history`, `search_moderation_subjects`, `repeat_offenders`, `get_escalation_settings`, `set_escalation_settings`, `escalation_suggestions`, `dismiss_escalation_suggestion`, `list_member_notes`, `add_member_note`, `delete_member_note`, `list_audit`, `get_spam_settings`, `set_spam_settings` | 290 |
| `CommunityWebhooks` | `create_webhook`, `list_webhooks`, `delete_webhook`, `rotate_webhook`, `verify_webhook`, `post_webhook_message` | 250 |

The shared constructor, row mappers and `cleanup_expired_report_evidence` stay in `postgres/communities.rs`; the trait files are its children. Method signatures, SQL, transaction boundaries and permission checks do not change.

## Alternatives considered

- **Keep one trait and delegate to inherent methods split across files.** No application-layer change, but it adds 65 forwarding methods that must be kept in step with the trait, and the port stays as broad as before.
- **Also give `CommunityService` a separate `Arc` for each trait.** Each use case would then depend only on what it needs. It changes the constructor, bootstrap and the test harnesses, and with one implementation there is little to gain today. The traits above leave this open.
- **Split `CommunityService` into several services.** A larger redesign that also changes the HTTP layer. Nothing currently requires it.
- **Leave it as it is.** Nothing is broken. The cost is that every community change happens in one very large file.

## Consequences

- Community persistence code is found by area, and no implementation file should exceed about 400 lines.
- `CommunityService`, `bootstrap.rs` and the way test harnesses construct the repository stay the same. Code that calls a method on the concrete `PgCommunityRepository` must import that method's trait.
- A new method has to be placed in one of the seven traits. A method that fits none is a reason to reconsider the grouping, not to grow `CommunityModeration`, which is already the broadest.
- The change is mechanical. It is verified by `cargo clippy --workspace --all-targets -- -D warnings`, the backend tests, and a comparison showing that method bodies are unchanged.

### Follow-up work

1. Split `postgres/communities.rs` and the port as described, in one commit.
2. Split the `CommunityService` `impl` and the HTTP community handlers into files with the same area names. This needs no further decision.
3. Consider the same approach for `MessageRepository` (25 methods; its implementation is about 1,500 lines) once the community split has proved useful.
