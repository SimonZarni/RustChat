# RustChat API and Realtime Protocol

## 1. Purpose and status

This document records the current HTTP and WebSocket contract. Sections marked illustrative or planned describe future work; implemented endpoints are listed explicitly.

Use REST over HTTPS for request/response operations and WebSockets over WSS for realtime server-pushed events.

## 2. General API conventions

- Prefix APIs with `/api/v1`.
- Use JSON for ordinary request and response bodies.
- Use consistent resource naming and HTTP status codes.
- Validate all input on the server.
- Authenticate and authorize every protected operation.
- Return structured, non-sensitive error responses.
- Apply request body, pagination and rate limits.
- Document the contract using OpenAPI and keep it synchronized with implementation.

Illustrative endpoints:

```http
POST   /api/v1/auth/register
POST   /api/v1/auth/login
POST   /api/v1/auth/logout
GET    /api/v1/realtime   (WebSocket upgrade)

GET    /api/v1/conversations
POST   /api/v1/conversations
GET    /api/v1/conversations/{conversation_id}/messages
POST   /api/v1/conversations/{conversation_id}/messages

GET    /api/v1/servers
POST   /api/v1/servers
POST   /api/v1/servers/{server_id}/channels
```

The examples above mix implemented and planned paths; the tables below are authoritative for implemented routes. `/servers` is planned terminology; the implemented resource is `/communities`.

### Implemented: accounts and sessions

These endpoints exist (`backend/crates/http`). Conversations and membership are also implemented below; the remaining endpoints above are illustrative. Registration and login use a username and password. Registration can include an optional recovery email; a verification link is emailed when SMTP is configured.

### Implemented: instance administration

Instance administrators are assigned through the comma-separated `RUSTCHAT_ADMIN_USER_IDS` environment variable. The value is a list of account UUIDs; community roles do not grant instance-wide authority. An administrator can list the newest 100 accounts and suspend or restore a non-admin account. Suspension immediately revokes active sessions and prevents login. Administrators cannot suspend themselves or another configured administrator. Each actual state change is recorded in `instance_admin_audit_log`; repeated requests that leave the state unchanged do not add duplicate audit rows.

| Method and path | Auth | Success | Notes |
|---|---|---|---|
| `GET /api/v1/admin/users` | configured instance admin | `200 {"users":[...]}` | Newest 100 accounts; response omits email and credential data |
| `GET /api/v1/admin/audit?before={event_id}&limit=50` | configured instance admin | `200 {"events":[...],"next_cursor":...}` | Suspension and restoration history, newest first, same event shape and paging as the community audit; non-admin callers receive `403` |
| `PUT /api/v1/admin/users/{user_id}/suspension` | configured instance admin | `200 {"user":...}` | Body `{"suspended":true}` or `false`; self/admin targets return `409`; non-admin callers receive `403` |

| Method and path | Auth | Success | Notes |
|---|---|---|---|
| `POST /api/v1/auth/register` | none | `201 {"user": {...}}` | Body `{"username":"...","password":"...","email":"..."}`; email is optional and used for password recovery. The address starts unverified; recovery is sent only to a verified address. Does not log the user in. `403 REGISTRATION_CLOSED` when `RUSTCHAT_REGISTRATION=closed` |
| `POST /api/v1/auth/login` | none | `200 {"user": {...}}` | Sets the session cookie. A new session and token are issued on every login. When the account has two-step verification enabled the password alone does not sign in: the response is `202 {"mfa_required":true,"mfa_token":"..."}` with no cookie, and the client finishes with `POST /api/v1/auth/login/mfa` |
| `POST /api/v1/auth/login/mfa` | none + allowed `Origin` | `200 {"user": {...}}` | Body `{"mfa_token":"...","code":"..."}`; `code` is a six-digit authenticator code or a recovery code (case, spaces and hyphens ignored). The token is single-use, expires after 5 minutes and allows 5 attempts; a TOTP time step and a recovery code are each accepted once. Every failure is the same `401 INVALID_MFA_CODE`. Sets the session cookie |
| `GET /api/v1/auth/mfa` | cookie | `200 {"mfa":{"available":bool,"enabled":bool,"recovery_codes_remaining":n}}` | `available` is false when the server has no `RUSTCHAT_MFA_ENCRYPTION_KEY` |
| `POST /api/v1/auth/mfa/totp` | cookie + allowed `Origin` | `200 {"secret":"<base32>","otpauth_uri":"..."}` | Body `{"current_password":"..."}`. Starts enrolment and returns the secret once; it takes effect only after the next call. `409 MFA_ALREADY_ENABLED`, `503 MFA_UNAVAILABLE` |
| `POST /api/v1/auth/mfa/totp/confirm` | cookie + allowed `Origin` | `200 {"recovery_codes":[...]}` | Body `{"code":"123456"}`. Confirms the authenticator and returns ten one-time recovery codes, shown only now |
| `POST /api/v1/auth/mfa/disable` | cookie + allowed `Origin` | `204` | Body `{"current_password":"...","code":"..."}`; needs the password and a valid code, so a stolen session alone cannot remove it |
| `POST /api/v1/auth/mfa/recovery-codes` | cookie + allowed `Origin` | `200 {"recovery_codes":[...]}` | Same body; replaces all recovery codes |
| `POST /api/v1/auth/logout` | cookie | `204` | Revokes the current session and clears the cookie |
| `GET /api/v1/auth/me` | cookie | `200 {"user": {...}}` | |
| `GET /api/v1/auth/profile` | cookie | `200 {"profile": {...}}` | Current user's profile (`id`, `username`, `display_name`, `bio`, `updated_at`) |
| `PATCH /api/v1/auth/profile` | cookie | `200 {"profile": {...}}` | Body `{"display_name":"...","bio":"..."}`; display name up to 64 characters, bio up to 280 |
| `GET /api/v1/auth/privacy` | cookie | `200 {"privacy": {...}}` | Read own discoverability, profile visibility, and presence visibility settings |
| `PATCH /api/v1/auth/privacy` | cookie + allowed `Origin` | `200 {"privacy": {...}}` | Body `{"discoverable":bool,"profile_visibility":"everyone"|"conversation_members","presence_visible":bool}`; `presence_visible` defaults to true when omitted and presence is visible only to users who share a conversation |
| `PATCH /api/v1/auth/username` | cookie + allowed `Origin` | `200 {"user": {...}}` | Body `{"username":"..."}`; normalized case-insensitively and subject to the registration username rules; conflicts return `409 USERNAME_TAKEN` |
| `GET /api/v1/users/{username}/profile` | cookie | `200 {"profile": {...}}` | Exact username lookup; `404` when undiscoverable or private to another user; existing conversation members can view a conversation-only profile |
| `GET /api/v1/auth/sessions` | cookie | `200 {"sessions": [{id, created_at, expires_at, current}]}` | Own live sessions only (max 100) |
| `DELETE /api/v1/auth/sessions/{id}` | cookie | `204` | Own sessions only; another user's or unknown id is `404` |
| `POST /api/v1/auth/password` | cookie + allowed `Origin` | `204` | Body: `current_password`, `new_password`; wrong current password returns generic `INVALID_CREDENTIALS`; keeps the current session and revokes other sessions atomically with the password update |
| `GET /api/v1/auth/email` | cookie | `200 {"email":{"email":"..."|null,"verified":bool}}` | The caller's recovery address and whether it is confirmed |
| `PUT /api/v1/auth/email` | cookie + allowed `Origin` | `200 {"email":{...}}` | Body `{"email":"..."|null,"current_password":"..."}`; the password is re-checked (shared login limits). A new address is unverified and a confirmation link is sent when SMTP is configured; `null` or an empty string removes the address |
| `POST /api/v1/auth/email/resend` | cookie + allowed `Origin` | `202` | Sends a fresh confirmation link to an unverified address (no-op when none or already confirmed); at most 3 per hour per account; `503 EMAIL_UNAVAILABLE` without SMTP |
| `POST /api/v1/auth/email/verify` | none + allowed `Origin` | `204` | Body `{"token":"..."}`; the link from the email, single-use, valid 24 hours, usable from any browser; `400 INVALID_ACCOUNT_TOKEN` when unknown, used, expired or for an address the account no longer has; `409 EMAIL_ADDRESS_IN_USE` when another account already confirmed it. Limited per client network |
| `POST /api/v1/auth/password-reset/request` | none | `202` | Body `{"email":"..."}`. Returns the same response for unknown, unverified and eligible addresses (mail goes only to a verified address); requires SMTP configuration. Reset tokens expire after one hour and only token digests are stored |
| `POST /api/v1/auth/password-reset/complete` | none | `204` | Body `{"token":"...","new_password":"..."}`. Tokens are single-use; successful reset revokes all existing sessions |
| `POST /api/v1/auth/deactivate` | cookie + allowed `Origin` | `204` | Body: `{"current_password":"..."}`; revokes all sessions and clears the cookie. A later successful password login reactivates the account. Community owners must transfer ownership first (`409 ACCOUNT_OWNS_COMMUNITIES`). Current-password checks use the login IP and username rate limits |
| `POST /api/v1/auth/delete` | cookie + allowed `Origin` | `204` | Body: `{"current_password":"...","confirm":true}`; permanently tombstones the account, clears profile details, removes memberships, and revokes sessions. Messages and audit references are retained with the account's user ID; community ownership must first be transferred. Historical backups can retain pre-deletion data until their configured retention period expires |

`user` is `{id, username, created_at}`. `profile` is `{id, username, display_name, bio, updated_at}`. Times are RFC 3339 UTC. `GET /healthz` is a process liveness check and returns `{"status":"ok"}`. `GET /readyz` checks PostgreSQL connectivity and returns `{"status":"ok"}` with `200`, or `{"status":"unavailable"}` with `503`. Both are outside the `/api/v1` prefix. `GET /metrics` returns low-cardinality process-local HTTP response counters, database readiness and configured storage status in Prometheus text format; when attachment storage is configured, a signed bucket probe supplies `rustchat_storage_ready`. It is available only on the private server network and Caddy returns `404` for external requests. Readiness of the main application remains database-only.

Profile lookup is exact by username. When `discoverable` is false, unrelated users cannot resolve the account or start a new direct/group conversation with it by username. `profile_visibility=conversation_members` restricts profile details to the owner and users who already share a conversation; usernames still appear to current conversation members for messaging. Privacy checks are enforced on the server.

**Constraints and rules**

- Usernames: 3 to 32 characters, `[A-Za-z0-9_]`, case-insensitive. Passwords: 12 to 128 characters.
- Bodies must be `application/json`, at most 16 KiB, with no unknown fields.
- Session cookie: `__Host-rustchat_session` (`rustchat_session` when `RUSTCHAT_COOKIE_SECURE=false`, local development only). `HttpOnly`, `Secure`, `SameSite=Strict`, `Path=/`, `Max-Age` equal to the session lifetime. The value is a 256-bit random token; only its SHA-256 is stored server-side. Sessions end after `RUSTCHAT_SESSION_IDLE_TIMEOUT_DAYS` (default 7) without activity, in addition to the 30-day absolute limit; activity is recorded at most every five minutes. The token is rotated at most once every 24 hours: the response to the first authenticated request after that carries a replacement `Set-Cookie`, and the previous token keeps working for 60 seconds so requests already in flight are not signed out (the grace period never triggers another rotation). The WebSocket session re-check enforces the idle timeout but does not record activity or rotate.
- CSRF: every non-`GET`/`HEAD`/`OPTIONS` request under `/api/v1` must carry an `Origin` header exactly matching an entry in `RUSTCHAT_ALLOWED_ORIGINS`, otherwise `403 ORIGIN_NOT_ALLOWED`. This includes login and register.
- Responses under `/api/v1` carry `Cache-Control: no-store`.
- Rate limiting (see below): `429 RATE_LIMITED` with a `Retry-After` header (whole seconds).
- Failed login is the same `401 INVALID_CREDENTIALS` whether the account exists, the username is malformed or the password is wrong, and unknown accounts still pay the hashing cost. Registration necessarily reveals whether a username is taken (`409 USERNAME_TAKEN`).

**Rate limits** (fixed windows, shared through PostgreSQL in the server deployment):

| Limit | Counts | Default |
|---|---|---|
| Login per client network | every attempt, any outcome | 30 per 15 minutes |
| Login per username | failed attempts only; a successful login clears it | 10 per 15 minutes |
| Register per client network | every attempt, any outcome | 5 per hour |

Set login and registration caps with `RUSTCHAT_LOGIN_PER_IP_LIMIT`, `RUSTCHAT_LOGIN_PER_USERNAME_LIMIT`, and `RUSTCHAT_REGISTER_PER_IP_LIMIT` (each 1–100000); their time windows remain 15 minutes, 15 minutes, and one hour. `RUSTCHAT_GROUP_MEMBER_LIMIT` sets the group cap (2–500), and `RUSTCHAT_DB_MAX_CONNECTIONS` sets the PostgreSQL pool size. Limits are checked before any password hashing, so a limited request costs almost nothing. Usernames are case-folded and counted whether or not the account exists, so a `429` never reveals which accounts exist. A client network is the IPv4 address or the IPv6 /64 prefix. By default it is the TCP peer address and `X-Forwarded-For` is ignored; set `RUSTCHAT_TRUSTED_PROXY_HOPS=N` only when the server is reachable exclusively through N reverse proxies, in which case the entry N places from the right of `X-Forwarded-For` is used. If that header is missing or malformed the peer address is used. Every other authenticated `/api/v1` route has per-user budgets in classes of its own, so a burst of one kind cannot starve another: reads (600 per minute), message sends (60 per minute), creations of conversations, communities, channels, categories, roles and invites (30 per hour) and all other writes (120 per minute). Requests that fail authentication spend a per-network budget (120 per minute). Over-budget requests get `429 RATE_LIMITED` with `Retry-After`. Configure them with `RUSTCHAT_API_READ_LIMIT`, `RUSTCHAT_API_WRITE_LIMIT`, `RUSTCHAT_MESSAGE_SEND_LIMIT`, `RUSTCHAT_CREATE_LIMIT` and `RUSTCHAT_UNAUTHENTICATED_LIMIT` (each 1–100000; the windows are fixed). Unlike the authentication limits, these counters live in each server process's memory (bounded), so with several instances each has its own budget. Every request spends budget whether or not it later succeeds. The WebSocket gateway is limited by its own subscription, frame and typing limits, and the health, readiness and metrics routes are not limited.

**Error codes in use:** `VALIDATION_ERROR` (422), `USERNAME_TAKEN` (409), `REGISTRATION_CLOSED` (403), `INVALID_CREDENTIALS` (401), `UNAUTHENTICATED` (401), `ORIGIN_NOT_ALLOWED` (403), `BAD_REQUEST` (400/415/422), `PAYLOAD_TOO_LARGE` (413), `RATE_LIMITED` (429), `NOT_FOUND` (404), `EMAIL_UNAVAILABLE` (503), `INVALID_ACCOUNT_TOKEN` (400), `EMAIL_ADDRESS_IN_USE` (409), `MFA_REQUIRED` (401), `INVALID_MFA_CODE` (401), `MFA_ALREADY_ENABLED` (409), `MFA_UNAVAILABLE` (503), `INVALID_CONVERSATION` (422), `MEMBER_LIMIT` (422), `SOCIAL_CONFLICT` (409), `IDEMPOTENCY_CONFLICT` (409), `INVALID_REACTION` (422), `INVALID_REACTION_REQUEST` (400), `INVALID_DELIVERY_CURSOR` (422), `INTERNAL` (500).

**Not yet implemented:** WebAuthn/passkeys and other second factors, and key rotation for stored authenticator secrets. Authentication rate-limit state is shared through PostgreSQL, with hashed keys and expiry. Password reset reuses the login IP and per-username rate limit budgets. Password change reuses login IP and per-username failure limits. Several server instances can share one database; see the realtime section.

### Implemented: conversations and membership

All routes require the session cookie. Mutating routes also require an allowed `Origin`.

| Method and path | Success | Notes |
|---|---|---|
| `POST /api/v1/conversations` | `201 {"conversation": {...}}` | Body is `{"type":"direct","username":"bobby"}` or `{"type":"group","usernames":["bobby","carol"],"name":"Weekend plans"}`; `name` is optional and groups only (trimmed, 1-80 characters, no control characters; invalid names return `422`). Group creator is included automatically. Repeated direct creation returns the same conversation |
| `GET /api/v1/conversations?before={cursor}&limit=50` | `200 {"conversations":[...],"next_cursor":...}` | Caller’s conversations only, most recent activity first; default limit 50, maximum 100. Each entry adds `last_activity_at`, `last_message` and `unread_count` (see below). `before` is the opaque cursor from a previous `next_cursor`; a malformed or old bare-UUID cursor returns `400` |
| `GET /api/v1/conversations/{id}` | `200 {"conversation": {...}}` | Non-members and unknown IDs both receive `404` |
| `GET /api/v1/conversations/{id}/members` | `200 {"members":[{"id","username","created_at"}]}` | Profile details are returned only to current conversation members; unknown conversations and non-members both receive `404` |
| `POST /api/v1/conversations/{id}/members` | `204` | Body `{"username":"david"}`. Existing members can add members to groups |
| `DELETE /api/v1/conversations/{id}/members/{user_id}` | `204` | Existing group members can remove any group member, including themselves. Direct membership is fixed |

`conversation` contains `{id, kind, name, created_by, created_at, members}`; `name` is `null` for direct conversations and unnamed groups. `kind` is `direct` or `group`; timestamps are RFC 3339 UTC. Exact username matching follows the existing case-insensitive username rules. Unknown usernames return `404`. The group member cap defaults to 100 including the creator, is configured by `RUSTCHAT_GROUP_MEMBER_LIMIT`, and accepts values 2–500. Adding a current member is idempotent. Rejected group sizes return `422 MEMBER_LIMIT`; invalid group operations return `422 INVALID_CONVERSATION`.

Every read and membership mutation is scoped to caller membership in the database. Any group member can manage group membership. Community channel operations additionally enforce role permissions. Conversation list cursors use the last conversation ID from the prior page; ordering is `(created_at, id)` descending.

### Implemented: friends and blocking

All routes require the session cookie; mutations also require an allowed `Origin`. Request endpoints accept exact usernames and intentionally return the same `404` for unknown, undiscoverable, or blocked accounts.

| Method and path | Success | Notes |
|---|---|---|
| `GET /api/v1/friends` | `200 {"users":[{"id","username"}]}` | Current friends |
| `GET /api/v1/friend-requests?direction=incoming\|outgoing` | `200 {"requests":[{"id","user":{"id","username"},"created_at"}]}` | Defaults to incoming |
| `POST /api/v1/friend-requests` | `200 {"id":"<request UUID>"}` | Body `{"username":"bobby"}`; duplicate, already-friends, or pending reverse request returns `409 SOCIAL_CONFLICT` |
| `POST /api/v1/friend-requests/{id}/accept` | `204` | Recipient only; creates friendship |
| `POST /api/v1/friend-requests/{id}/reject` | `204` | Recipient only |
| `DELETE /api/v1/friend-requests/{id}` | `204` | Sender cancels an outgoing request |
| `DELETE /api/v1/friends/{user_id}` | `204` | Either friend can end the friendship |
| `GET /api/v1/blocks` | `200 {"users":[{"id","username"}]}` | Accounts blocked by the caller |
| `POST /api/v1/blocks` | `204` | Body `{"username":"bobby"}`; removes a friendship and pending requests in either direction |
| `DELETE /api/v1/blocks/{user_id}` | `204` | Removes the caller's block |

Blocking hides profiles and presence in both directions, prevents new friend requests and direct conversations, rejects new direct messages in an existing direct conversation, and prevents creating or adding users together in a new group when any pair has blocked each other. Existing conversation history remains available to existing members. Blocking is enforced server-side.

### Implemented: in-app notifications

All routes require the session cookie; writes also require an allowed `Origin`. Notifications cover direct messages, @mentions, friend requests, and owner-facing community events for member joins and channel creation. Records are durable, unread counts are computed server-side, and message text is never included.

| Method and path | Success | Notes |
|---|---|---|
| `GET /api/v1/notifications?limit=50` | `200 {"notifications":[...],"unread_count":2,"next_cursor":null}` | 1–100 notifications newest first. Optional `read` is `all`, `read` or `unread`; optional `kind` is one of the notification kinds below. For the next page pass both `before_created_at` and `before_id` from `next_cursor`. The composite cursor keeps equal timestamps stable; unread_count remains the overall unread total. Actor username may be null. |
| `PUT /api/v1/notifications/{id}/read` | `204` | Recipient only; other users' notification IDs return `404` |
| `PUT /api/v1/notifications/read-all` | `204` | Marks the caller's unread items as read |
| `PUT /api/v1/notifications/read-selected` | `204` | Body `{"notification_ids":["<uuid>",...]}`; 1–100 distinct IDs, all owned by the caller. Updates are atomic and retrying is safe; any unavailable ID returns `404` without changing the others. |
| `GET /api/v1/notifications/dnd-schedule` | `200` | Returns quiet-hours schedule (disabled by default) |
| `PUT /api/v1/notifications/dnd-schedule` | `200` | Saves `HH:MM` local times, timezone, and ISO weekdays |
| `GET /api/v1/notifications/push-config` | `200` | Reports whether VAPID background delivery is configured and its public key |
| `POST /api/v1/notifications/push-subscriptions` | `201` | Saves this authenticated browser's PushSubscription (maximum 10 per account) |
| `DELETE /api/v1/notifications/push-subscriptions/{id}` | `204` | Removes only the caller's subscription |
| `GET /api/v1/communities/{id}/notification-preferences` | `200` | Member-only event-category settings, enabled by default |
| `PUT /api/v1/communities/{id}/notification-preferences` | `200` | Saves member-event and channel-event toggles |
| `GET /api/v1/conversations/{id}/notification-preferences` | `200` | Caller must be able to access the conversation/channel; absent settings return enabled defaults |
| `PUT /api/v1/conversations/{id}/notification-preferences` | `200` | Saves message/mention toggles and permanent or timed mute |

Each item contains `id`, `kind` (`direct_message`, `mention`, `friend_request`, `community_event`, `missed_call` or `thread_reply`), optional `actor_id`/`actor_username`, optional `conversation_id`/`message_id` and `community_id`/`event_type`, `created_at`, and nullable `read_at`. Friend request accept/reject/cancel also marks its notification read. Advancing a conversation read cursor marks direct-message and mention notifications through that sequence as read. Conversation/channel preferences default to enabled messages and mentions; a mute suppresses both notification kinds while preserving message delivery. Timed mute accepts an RFC3339 `muted_until` in the future; permanent mute uses `muted: true` and `muted_until: null`. Community alert settings independently control member join/leave/removal events and channel create/update/delete events. Browser alerts can use the in-tab Notification API or Web Push via the service worker; Web Push can display alerts while the app is closed. Quiet hours suppress both browser delivery modes. Push payloads contain a generic notification summary and a local app URL, without message content. Message alerts include the message ID in that URL so the app can open the matching notification after sign-in; other alerts open the inbox.

The web settings check browser permission, the browser subscription and server push configuration and offer retry or removal when a saved setup is unavailable. A browser subscription does not guarantee provider delivery or prove that the server still retains it. In-tab alerts use a per-account Web Lock when available and local storage to reduce duplicate alerts across tabs; without Web Locks the fallback is best effort. Inbox refresh continues if displaying a browser alert fails. In-tab alerts are suppressed while the quiet-hours schedule is unavailable; the persistent inbox remains available. Reconnect refreshes notifications and pending call invitations.

The member profile response is the supported way for a conversation participant to resolve member IDs to usernames. It does not provide a global user directory.

### Implemented: communities, channels and roles

| Method and path | Success | Notes |
|---|---|---|
| `POST /api/v1/communities` / `GET /api/v1/communities` | `201` / `200` | Create a community; list caller memberships |
| `GET /api/v1/communities/{id}/members` | `200` | Members visible to current community members |
| `DELETE /api/v1/communities/{id}/members` | `204` | Leave; owner must transfer ownership first |
| `DELETE /api/v1/communities/{id}/members/{user_id}` | `204` | Remove another member with `MANAGE_MEMBERS`; owner and self-removal are denied |
| `POST /api/v1/communities/{id}/invites` | `201` | Optional `ttl_seconds`, `max_uses`; invite codes are returned once and stored as digests |
| `GET /api/v1/communities/{id}/invites` | `200` | Lists invitation metadata for callers with invite-management permission; token material is never returned |
| `DELETE /api/v1/communities/{id}/invites` | `204` | Body `{"invite_code":"..."}`; caller needs invite-management permission |
| `DELETE /api/v1/communities/{id}/invites/{invite_id}` | `204` | Revokes a listed invitation by ID; caller needs invite-management permission |
| `POST /api/v1/communities/join` | `200` | Body `{"invite_code":"..."}`; checks expiry, revocation and use limit |
| `GET` / `POST /api/v1/communities/{id}/channels` | `200` / `201` | List visible channels or create one; POST accepts name, description, read_only, optional category_id, and `channel_type` (`text` by default, `voice` or `forum`) |
| `PATCH` / `DELETE /api/v1/communities/{id}/channels/{channel_id}` | `200` / `204` | Rename, describe, set read-only, reorder, change category_id, or delete a channel |
| `GET /api/v1/communities/{id}/categories` | `200` | List ordered categories for a community member |
| `POST /api/v1/communities/{id}/categories` | `201` | Create category; requires `MANAGE_CHANNELS` |
| `PATCH` / `DELETE /api/v1/communities/{id}/categories/{category_id}` | `200` / `204` | Rename/reorder or delete; deletion leaves assigned channels uncategorized |
| `GET` / `POST /api/v1/communities/{id}/roles` | `200` / `201` | List or create roles with delegated permissions |
| `PATCH` / `DELETE /api/v1/communities/{id}/roles/{role_id}` | `200` / `204` | Edit/reorder or delete a custom role; default role cannot be deleted |
| `POST` / `DELETE /api/v1/communities/{id}/members/{user_id}/roles/{role_id}` | `204` | Assign/remove a role subject to hierarchy |
| `GET /api/v1/communities/{id}/members/{user_id}/roles` | `200 {"role_ids":[...]}` | List assigned roles for an existing member; requires manage members |
| `GET /api/v1/channels/{channel_id}/permissions/{role_id}` | `200 {"allow":0,"deny":0,"revision":0}` | Read the saved override and revision, or zero masks and revision if none; requires manage channels |
| `PUT /api/v1/channels/{channel_id}/permissions/{role_id}` | `204` | Set channel allow/deny permission bits |
| `POST /api/v1/channels/{channel_id}/voice-token` | `200 {"url":"wss://voice.example","token":"<short-lived JWT>","expires_at":<unix seconds>,"sources":["microphone"],"video_limit":8}` | Issues a ten-minute room-scoped LiveKit token only for voice channels when the caller has `VIEW` and `CONNECT_VOICE`; non-members and denied users receive `404`. The API secret is never sent to clients. Returns `503 VOICE_UNAVAILABLE` if LiveKit is not configured |
| `GET /api/v1/channels/{channel_id}/video-restrictions` | `200 {"can_moderate":bool,"members":[{"user_id","username"}]}` | For anyone who may join the voice channel; `members` is empty unless the caller has manage members |
| `PUT` / `DELETE /api/v1/channels/{channel_id}/video-restrictions/{user_id}` | `204` | Turn a member's camera and screen sharing off, or allow them again. Requires manage members and a higher rank than the member; the owner and the caller cannot be targets; otherwise `404`. Returns `502 VOICE_SERVER_UNREACHABLE` if LiveKit cannot be reached; the change is already stored, and repeating the request applies it to the running room |
| `POST /api/v1/conversations/{conversation_id}/voice-token` | same | Issues a room-scoped token to a current direct/group conversation member; community channel conversations cannot use this route. Non-members and blocked access receive `404` |

The voice dialog distinguishes the server's unconfigured response from a failed LiveKit connection and gives retry guidance. Microphone permission, missing-device and device-in-use errors receive browser-facing guidance without displaying raw device or connection errors. These diagnostics do not prove media flow or validate LiveKit server credentials before joining.

`CONNECT_VOICE` is permission bit 512. Voice token issuance also requires `VIEW`; new community default roles allow voice connections, and a channel override can deny them. The server issues a short-lived HS256 JWT with a room grant scoped to that voice channel and no room-administration grant.

**Camera and screen sharing.** `sources` lists what the token may publish: `microphone`, `camera` and `screen_share` (screen audio is never granted). With `RUSTCHAT_VIDEO_ENABLED` off, the default, every token is `["microphone"]`. With it on, direct and group call members get all three; in a community voice channel `camera` needs `USE_CAMERA` (bit 1024) and `screen_share` needs `SHARE_SCREEN` (bit 2048). Both are off by default for every role; the community owner holds them implicitly, and channel overrides can allow or deny them. Clients should offer only the listed controls and ignore names they do not know. A permission change applies to newly issued tokens: someone already in a room keeps their grant until they leave or the server removes them (LiveKit does not re-check the token during a session). Media is encrypted in transport but not end to end: the LiveKit server can access it. The exception is video: a moderator's block and the per-room limit are applied to people already in a room through LiveKit's server API.

**Moderator blocks.** A block applies to one member in one community voice channel and lasts until a moderator lifts it, including after leaving and rejoining. New tokens omit `camera` and `screen_share`, and the running session loses them. Both changes are audited (`voice.video_restricted`, `voice.video_restored`). A token issued just before the block stays valid for up to ten minutes, so a modified client could reconnect with it; repeating the block stops that session. Direct and group calls have no moderators.

**Video limit.** `video_limit` is the most camera and screen tracks a room takes at once (`RUSTCHAT_VIDEO_MAX_STREAMS`, default 8). Clients should disable their video controls at the limit and unpublish, not only mute, a camera that is turned off, because a muted track still counts. The server enforces the limit when LiveKit reports `track_published`: it withdraws the publisher's video sources, which removes the track, then gives them back. Without webhooks only the client applies the limit.
| `PATCH /api/v1/communities/{id}` | `200` | Update community settings; owner only |
| `POST /api/v1/communities/{id}/ownership` | `204` | Transfer ownership to an existing member |
| `DELETE /api/v1/communities/{id}` | `204` | Delete community with explicit name confirmation; audit record is retained |

Channel override updates replace the full allow/deny masks. Clients can send `expected_revision` from the GET response; an atomic revision mismatch returns `409 CHANNEL_OVERRIDE_CONFLICT` and does not change the override. Each successful write advances the revision. For backward compatibility requests without this field remain unconditional and can overwrite another update. Apply migration 0066 before starting the updated backend. The current permission evaluator combines member role grants, then channel allows, then channel denies (deny wins). A permission bit cannot be both allowed and denied in one override. Custom roles are ordered from highest rank (position 1) to lowest; delegated managers can edit, delete, assign, or remove only roles below their highest assigned custom role, cannot move a role to their rank or above, and cannot grant permissions they do not hold. Community owners can manage all roles. Audit entries are written for community settings changes, ownership transfers, community deletion, member removal and invitation creation and revocation; role, category and channel changes are not audited yet. The history is readable at `GET /api/v1/communities/{id}/audit?before={event_id}&limit=50` (newest first, default 50, maximum 100; `before` is the `next_cursor` of the previous page) by callers allowed to manage the community, and everyone else receives `404`. Each event is `{id, event_type, actor, target, details, created_at}` with `actor`/`target` as `{id, username}` or `null`. The log of a deleted community is retained but no longer reachable through this route. Categories can be created, renamed, reordered and deleted in the web client; channels can be assigned or moved between categories. The web client does not yet expose every administrative API.

### Implemented: plain-text messages

Both routes require the session cookie. Sending also requires an allowed `Origin`.

A message send may include `expected_user_id`, `draft_revision` and `draft_content`. The expected user must match the session. When the revision and exact draft text still match, the send clears that draft atomically; a newer draft is retained. Older clients may omit these fields. A person may hold 1,000 non-empty drafts per conversation; creating another returns `409 DRAFT_LIMIT`. Because the server then holds no draft for that slot, the web client keeps the text on the device and sends without the draft fields.

Drafts contain text and an optional quote-reply target; staged attachments remain local to the composer. Each user may have at most 1,000 active drafts per conversation, including reply-only drafts. Empty revision tombstones remain until membership is removed. The web client refreshes open drafts on focus and every 15 seconds, and asks the user to resolve conflicting edits. If browser storage is unavailable, recovery of an unsent or uncertain send after closing the tab is not guaranteed. Deploy the updated backend before the updated web client.

| Method and path | Success | Notes |
|---|---|---|
| `POST /api/v1/conversations/{id}/messages` | `201 {"message": {...}}` | Body `{"client_message_id":"<UUIDv7>","content":"Hello","reply_to_message_id":"<optional message UUID>","thread_root_id":"<optional root message UUID>","attachment_ids":["<UUID>"]}`. Reply targets and attachments must belong to this conversation. Empty content is allowed only with at least one attachment. Attachments are associated atomically with message creation. A retry with the same ID and same content/reply/attachment IDs returns the original message; changing any returns `409 IDEMPOTENCY_CONFLICT` |
| `GET /api/v1/conversations/{id}/messages?before_sequence=42&limit=50` | `200 {"messages":[...],"next_before":...}` | Member-only history, newest sequence first; default limit 50, maximum 100 |
| `GET /api/v1/conversations/{id}/draft?user_id={id}&thread_root_id={optional}` | `200 {"content":"...","revision":0,"reply_to_message_id":null,"reply_to_preview":null,"operation_id":null}` | Private to the authenticated member. An absent draft has revision 0. A supplied user ID must match the session; thread roots must belong to the conversation. The reply preview is null when its message is deleted or its sender is blocked. `operation_id` identifies the last accepted save or atomic send-clear operation. |
| `PUT /api/v1/conversations/{id}/draft` | `200 {"content":"...","revision":1,...}` | Body includes `user_id`, optional `thread_root_id`, optional `reply_to_message_id`, `content`, `revision`, and `operation_id`. The reply target must be a visible, non-deleted message in the conversation. Revision comparison rejects conflicting edits with `409 DRAFT_CONFLICT`; retrying the same operation and payload is idempotent. Empty content without a target creates a revision tombstone. |
| `GET /api/v1/conversations/{id}/files` | `200 {"files":[...],"next_before_sequence":null,"next_before_id":null,"used_bytes":0,"quota_bytes":null}` | Member-only, channel-read-permission-scoped metadata for ready files on visible, non-deleted messages. `category` is `all`, `image`, `pdf`, or `text`; `limit` defaults to 50 and is bounded to 100. Supply both `before_sequence` and `before_id` to page. Each file includes its message sequence and optional thread root. Usage and quota refer to the caller's own uploads across the instance; quota is null if storage is disabled. Blocked senders are excluded. |
| `GET /api/v1/conversations/{id}/pins` | `200 {"messages":[...]}` | Lists at most 50 non-deleted pinned messages, newest pin first, filtered for blocks and current channel access. |
| `PUT /api/v1/conversations/{id}/messages/{message_id}/pin` / `DELETE` | `204` | Idempotently pin or unpin. Private-conversation members can manage pins; community channels require view, history and manage-messages permissions. A 51st pin returns `409 PIN_LIMIT`; unauthorized or unavailable messages return `404`. |
| `GET /api/v1/conversations/{id}/messages?after_sequence=42&limit=50` | `200 {"messages":[...],"next_after":...}` | Reconnect sync, oldest missed sequence first; `before_sequence` and `after_sequence` cannot be combined |
| `PATCH /api/v1/conversations/{id}/messages/{message_id}` | `200 {"message":{...}}` | Edit own message; channel moderators with message-management permission may edit others. Body: `{"content":"Updated text"}` |
| `DELETE /api/v1/conversations/{id}/messages/{message_id}` | `200 {"message":{...}}` | Soft-delete own message or moderate a channel message; returns tombstone |
| `PUT /api/v1/conversations/{id}/read-cursor` | `200 {"cursor":{...}}` | Body `{"sequence":42}`; advances caller's cursor monotonically, no further than the latest sequence |
| `POST /api/v1/conversations/{id}/read-cursor/rewind` | `200 {"cursor":{...}}` | Body `{"sequence":41}`; "mark as unread": moves the caller's own read position back to that sequence so later messages count as unread again. It only moves backwards (a value at or above the current position leaves it unchanged), accepts 0 up to the latest sequence (`422 INVALID_READ_CURSOR` otherwise), does not touch inbox notifications, and publishes `read_cursor.updated`, so other members' "Seen" markers follow the new position |
| `GET /api/v1/conversations/{id}/read-cursors` | `200 {"cursors":[...]}` | Member-only; returns visible members' last-read sequence, defaulting to zero |
| `PUT /api/v1/conversations/{id}/delivery-cursor` | `200 {"cursor":{...}}` | Body `{"sequence":42}`; durably acknowledges the caller's highest processed sequence, advances monotonically, and cannot exceed the latest sequence |
| `GET /api/v1/conversations/{id}/delivery-cursors` | `200 {"cursors":[...]}` | Member-only delivery positions, defaulting to zero |
| `GET /api/v1/conversations/{id}/reactions?message_ids=<uuid,...>` | `200 {"reactions":[...]}` | Member-only reaction summaries for up to 100 message IDs; each summary includes emoji, count, and whether the caller reacted |
| `PUT /api/v1/conversations/{id}/messages/{message_id}/reactions` | `200 {"sequence":...,"changed":...,"reactions":[...]}` | Body `{"emoji":"👍"}`; adds the caller's reaction idempotently. Supported built-ins: 👍 ❤️ 😂 🎉 😮 😢 |
| `DELETE /api/v1/conversations/{id}/messages/{message_id}/reactions` | `200 {"sequence":...,"changed":...,"reactions":[...]}` | Body `{"emoji":"👍"}`; removes only the caller's matching reaction; repeated removal is idempotent |

`message` is `{id, conversation_id, sender_id, webhook_name, sequence, client_message_id, reply_to_message_id, thread_root_id, reply_count, last_reply_at, mentioned_user_ids, content, attachments, created_at, edited_at, deleted_at}`. Each attachment is `{id, file_name, media_type, byte_size}`; storage keys and signed URLs are never included in message history. `reply_to_message_id` is null for a root message and otherwise references a message in the same conversation. `mentioned_user_ids` contains distinct current members matched by case-insensitive `@username` tokens in the text (up to 100 unique names); unknown names and users outside the conversation remain ordinary text. Editing a message recomputes these IDs. Content is plain text, up to 4,000 Unicode characters and 16,000 UTF-8 bytes. Sequence numbers are allocated transactionally per conversation. `next_before` is the oldest sequence in the returned page when another page exists; pass it as `before_sequence` to continue. Unknown conversations and non-members both receive `404`.

### Implemented: attachments (initial slice)

These routes require the session cookie. Mutations also require an allowed `Origin`. They return `503 ATTACHMENTS_UNAVAILABLE` when S3-compatible storage is not configured.

| Method and path | Success | Notes |
|---|---|---|
| `POST /api/v1/conversations/{id}/attachments` | `201 {"attachment_id":"<UUID>","upload_url":"<signed URL>","required_content_type":"application/pdf","expires_at":"<RFC 3339>"}` | Body `{"file_name":"report.pdf","content_type":"application/pdf","byte_size":1234}`. Member-only; reserves quota and returns a five-minute signed staging upload URL |
| `POST /api/v1/attachments/{id}/complete` | `200 {"attachment":{...}}` | Copies the staged object, then verifies size and file signature on the copy and, when `RUSTCHAT_CLAMAV_ADDR` is set, scans it with ClamAV before marking it ready. `422 ATTACHMENT_REJECTED` means the scanner flagged the file (the upload and reservation are deleted); `503 ATTACHMENT_SCAN_UNAVAILABLE` means the scan could not run (fail closed: nothing is exposed, and the same call may be retried until the reservation expires) |
| `DELETE /api/v1/attachments/{id}` | `204` | Cancels/deletes an unassociated upload; a previously issued staging URL remains usable until expiry |
| `GET /api/v1/attachments/{id}/download` | `200 {"attachment":{...},"download_url":"<signed URL>","expires_at":"<RFC 3339>"}` | Current conversation members only; returns a short-lived signed download URL. Download URLs always force `application/octet-stream` attachments |
| `GET /api/v1/attachments/{id}/preview` | `200 {"attachment":{...},"download_url":"<signed URL>","expires_at":"<RFC 3339>"}` | Same authorization as download. Only for PNG, JPEG, GIF and WebP files whose signature was verified on completion; any other type returns `415 UNSUPPORTED_ATTACHMENT_TYPE`. The signed URL serves the verified image type inline for use in an `<img>` element; SVG, PDF and text are never previewed |
| `GET /api/v1/conversations/{id}/messages/{message_id}/attachments` | `200 {"attachments":[...]}` | Member-only metadata lookup used to refresh realtime messages |
| `POST /api/v1/conversations/{id}/messages/{message_id}/attachments` | `200 {"attachments":[...]}` | Body `{"attachment_ids":["<UUID>"]}` (1 to 10): links completed, unattached uploads the caller owns to a message the caller sent in this conversation, then returns the message's attachments. `404` unless the caller sent that message, it is not deleted, and the caller may still send in the channel (not read-only); also `404` if any upload is not the caller's, not ready, or already linked. `422` for duplicate IDs or more than 10 attachments on the message in total. The web client attaches files when sending the message and does not use this route |

Per-file size defaults to 25 MiB (maximum 100 MiB); per-user ready-file quota defaults to 2 GiB. The browser uploads directly to the S3-compatible endpoint, so it must be reachable from clients and allow the exact web origin through bucket CORS. Supported signatures currently include PNG, JPEG, GIF, WebP, PDF and plain text. Database records metadata; object bytes remain in the separately operated store.

Each new message, resolved member mentions, and its `message.created` outbox event commit in the same PostgreSQL transaction. Reply and mention IDs appear in history and durable event payloads. Edits recompute mention relationships and append a `message.updated` event; deletes clear mention relationships and append a `message.deleted` event atomically. Every server instance runs a publisher that claims pending outbox rows with a 30-second lease (`FOR UPDATE SKIP LOCKED`), so each event is dispatched by exactly one instance; it hands the message to its own WebSocket clients and announces the message id to the other instances, which read it and deliver it to theirs. A claim abandoned by a crashed instance becomes available again when its lease expires (at-least-once delivery). `published_at` means forwarded to this process's bounded event bus, not delivered to every client; reconnect and reload recent history to recover missed events and updates to older messages.

### Implemented: WebSocket message delivery

Connect to `GET /api/v1/realtime` over WebSocket/WSS. The handshake requires the existing session cookie and an exact allowed `Origin`; the session is revalidated every 30 seconds. The server accepts JSON control frames:

```json
{"type":"subscribe","conversation_id":"<uuid>"}
{"type":"unsubscribe","conversation_id":"<uuid>"}
{"type":"typing","conversation_id":"<uuid>","active":true}
{"type":"ack","conversation_id":"<uuid>","sequence":42}
```

Subscriptions are checked against current conversation or channel visibility and capped at 100 per connection. The server sends `subscribed` / `unsubscribed` acknowledgements and `message.created`, `message.updated`, or `message.deleted` events using the envelope described in section 6. Socket writes time out after five seconds; a blocked sink ends the connection so the client can reconnect and sync. PostgreSQL-backed WebSocket integration includes a real slow-reader case that stops consuming frames while maximum-size events create TCP backpressure, then confirms the gateway disconnects it within the bounded timeout. Membership and permissions are rechecked every 30 seconds. Each instance's local message event bus holds at most 512 messages; a lagging connection is closed with code 1013 and should reconnect, then reload recent history. Heartbeats are sent every 25 seconds; a connection without a pong for 75 seconds is closed. Typing signals are accepted only for subscribed conversations, checked against current membership, throttled per connection, broadcast ephemerally, and acknowledged with `typing_ack`; clients expire the indicator if a stop signal is missed. Reaction state is durable in PostgreSQL; `reaction.added` and `reaction.removed` events are broadcast to other subscribers through a bounded local bus on each instance (and are shared with the other instances, see below). If a connection falls behind that bus, it closes with code 1013; reconnect reloads reaction summaries for the visible message page. Delivery acknowledgements use the `ack` command with the highest message sequence the client has processed; the server validates membership and sequence, persists a monotonic delivery cursor, and replies with `delivery_ack`. Other subscribers receive `delivery_cursor.updated`; reconnecting clients reload cursors over HTTP. If a client falls behind the read- or delivery-cursor bus, the server closes it with code 1013 so it reconnects and refreshes durable cursor snapshots. PostgreSQL-backed integration tests verify lag-close and reconnect/resubscribe for the message, reaction, read-cursor, delivery-cursor, and community event buses. Several server instances can run against one database and share events through PostgreSQL `LISTEN/NOTIFY` on one channel. An instance delivers an event to its own clients immediately and queues it (1,024 events, newest dropped when full) for the others, which replay it into their local buses; an instance ignores its own notifications. A notification is limited to 8,000 bytes, so events over 7,500 bytes are not shared and message events carry only the message id, which receiving instances load from the database. Events are hints: if an instance's notification connection is lost, every WebSocket on that instance is closed with code 1013 so clients reconnect and resynchronize from durable history. See ADR 0014. Read-cursor updates are durable in PostgreSQL, broadcast to other subscribed members as `read_cursor.updated`, and reloaded after reconnect. Presence is ephemeral and tied to live connections: the first and last WebSocket connection of a user, across all server instances, announce online/offline, multiple tabs and instances count as one user, and subscribers receive a current status snapshot. Each instance records its connections in `presence_connections` and refreshes them every 20 seconds; rows not refreshed for 60 seconds (a crashed instance) stop counting, though no offline event is sent for them. Presence is disclosed only to users sharing at least one conversation and only when `presence_visible` is enabled; turning it off sends a clear event.

Community membership and channel mutations emit `members.updated` or `channels.updated` events to connected members of that community. The version 1 envelope carries `payload.community_id`; clients reload the corresponding member, channel, and category resources over HTTP. These events are invalidations rather than authoritative resource snapshots and are not shared across server instances. A connection that falls behind the community event bus is closed with code 1013; on reconnect the client reloads community, channel, category, and open member-management state.

## 3. Request and response conventions

Pin changes, message edits and deletions send a content-free `pins.updated` hint with `version: 1` and `conversation_id` to authorized subscribers, including other tabs and server instances. The hint is ephemeral; clients reload the durable list after receiving it, after reconnecting and periodically while the conversation is open. It does not use message sequence numbers.

Use explicit request and response types. Avoid exposing database models directly as public API contracts.

A successful response should provide the resource or operation result needed by the client. Errors should use a stable machine-readable code and a safe human-readable message.

Example error:

```json
{
  "error": {
    "code": "FORBIDDEN",
    "message": "You do not have permission to perform this action."
  }
}
```

Do not expose stack traces, SQL errors, internal paths, secrets or sensitive authorization details.

## 4. Authentication and WebSockets

WebSocket connections must be authenticated using a deliberate mechanism compatible with the web and desktop clients. Avoid putting long-lived bearer tokens in URLs, where they may leak through logs and diagnostics.

The server must:

- validate the authenticated identity during connection setup,
- validate origin and deployment policy for browser clients,
- enforce connection and message-size limits,
- authorize subscriptions and actions,
- close or revalidate connections when sessions are revoked,
- avoid trusting client-supplied user IDs.

Use TLS for all production HTTP and WebSocket traffic.

## 5. WebSocket lifecycle

Conceptual lifecycle:

1. Client obtains an authenticated session.
2. Client opens a WSS connection.
3. Server authenticates the connection.
4. Client subscribes or synchronizes only to resources it is authorized to access.
5. Server sends events and acknowledgements.
6. Client handles disconnects with bounded exponential backoff and jitter.
7. Client reconnects and synchronizes from its last durable cursor.

The server must enforce limits for connections, subscriptions, inbound message sizes, event rates and queued outbound data. Slow clients must not create unbounded memory growth.

## 6. Event envelope

Use a versioned event envelope with a unique event ID and enough routing/order metadata for safe processing. `presence.updated` uses `{"type":"presence.updated","version":1,"event_id":"...","occurred_at":"...","payload":{"user_id":"...","online":true}}`; `online` is `false` for offline and `null` to clear a previously visible status when presence is hidden.

Illustrative event:

```json
{
  "type": "message.created",
  "version": 1,
  "event_id": "019...",
  "conversation_id": "019...",
  "sequence": 1024,
  "occurred_at": "2026-01-01T12:00:00Z",
  "payload": {
    "message_id": "019...",
    "sender_id": "019...",
    "client_message_id": "019...",
    "reply_to_message_id": null,
    "mentioned_user_ids": [],
    "content": "Hello RustChat!"
  }
}
```

The actual payload will depend on encryption mode and the final message schema. Do not assume plaintext content will be present once E2EE is implemented.

## 7. Event naming

Event types are stable, namespaced and versioned (all are version 1 today). Implemented server-to-client events:

| Event | Scope | Payload |
|---|---|---|
| `message.created`, `message.updated`, `message.deleted` | subscribed conversation | message fields; carries `conversation_id` and `sequence` |
| `reaction.added`, `reaction.removed` | subscribed conversation | `message_id`, `user_id`, `emoji`; carries `sequence` |
| `read_cursor.updated` | subscribed conversation, other members | `user_id`, `sequence` |
| `delivery_cursor.updated` | subscribed conversation, other members | `user_id`, `sequence` |
| `typing.started`, `typing.stopped` | subscribed conversation, other members; ephemeral | `user_id` |
| `presence.updated` | users sharing a conversation, subject to `presence_visible` | `user_id`, `online` |
| `channels.updated`, `members.updated` | community members; invalidation only | `community_id` |
| `notification.created` | named recipient only | `kind`; event ID is a source reference; no message content |
| `conversation.activity` | current private-conversation members | Content-free list-refresh hint; no conversation ID, push, or persistent notification |

Control replies to client commands are not versioned events: `{"type":"subscribed"|"unsubscribed","conversation_id":"..."}`, `typing_ack` (conversation_id), `delivery_ack` (conversation_id, sequence) and `{"type":"error","conversation_id":<id or null>,"code":"..."}`. Error codes are `BAD_REQUEST` (malformed or unknown command), `NOT_FOUND` (no access to the conversation), `SUBSCRIPTION_LIMIT` (more than 100 subscriptions) and `INVALID_DELIVERY_CURSOR`.

Not implemented: `conversation.read`, `channel.created`, `member.joined` and `member.removed`. Read state is delivered as `read_cursor.updated` and community changes as the two invalidation events above.

## 8. Message sending and idempotency

The plain-text send flow is implemented for conversations. The client supplies a stable UUIDv7 `client_message_id`; the database uniqueness scope is `(conversation_id, sender_id, client_message_id)`, and the fingerprint is SHA-256 over the exact content bytes plus the optional reply target.

The client generates a stable UUIDv7 client message ID before sending.

The server:

1. Authenticate the sender.
2. Verify access to the target conversation/channel.
3. Validate the payload and size.
4. Check the idempotency key and request fingerprint.
5. In one transaction, allocate sequence, persist the message and persist its outbox event.
6. Return the canonical message result and sequence.

The same key and same content/reply target resolve to the original message. The same key with different content or reply target returns a conflict. A conversation row lock serializes sequence allocation and retry checks; the message and outbox event commit atomically.

## 9. Acknowledgements and delivery semantics

Distinguish these states:

- **Accepted/persisted:** the server committed the message.
- **Published:** an event publisher processed the outbox record.
- **Received by client:** a connected client received the event.
- **Read:** a user/client advanced its read cursor.

Do not conflate server persistence with recipient delivery or reading.

The system should support at-least-once event delivery and idempotent client processing. Exactly-once delivery over an unreliable network is not promised.

## 10. Reconnection and synchronization

Realtime events are an optimization for low-latency updates, not the only source of truth.

After reconnecting, the client should request missed changes from a durable cursor. The backend checks current authorization before returning data. Clients deduplicate events by event ID or resource identity and apply sequence ordering.

Define behavior for expired cursors, deleted resources, revoked membership and events that are no longer visible to the user.

## 11. Valkey and event distribution

Valkey Pub/Sub may be used initially for ephemeral distribution between application instances. It is not durable and must not be the sole record of a business event.

The PostgreSQL outbox provides recoverability. If durable cross-instance streaming becomes necessary, evaluate a broker such as NATS JetStream without moving business rules into broker-specific code.

## 12. Compatibility and versioning

- Version externally visible APIs and event envelopes.
- Prefer additive changes where possible.
- Define how old clients handle unknown event types or fields.
- Do not silently change the meaning of an existing field.
- Update tests and documentation whenever a contract changes.

## 13. Related documents

- [Architecture](ARCHITECTURE.md)
- [Database](DATABASE.md)
- [Security](SECURITY.md)
## 14. Community reports

Community managers with `MANAGE_COMMUNITY` may GET or PUT `/api/v1/communities/{id}/join-controls`. PUT accepts `join_limit` (0 disables, otherwise up to 600 joins per rolling minute) and `pause_seconds` (60–86400). GET also returns `paused_until`. Saving resets the rolling counter and clears any pause. When the limit is reached, a subsequent otherwise valid join starts a pause; new joins receive HTTP 429 `JOINS_PAUSED` and `Retry-After`. Existing members can retry without consuming the limit. Invalid, expired, revoked and exhausted invitations do not trigger protection. The community lock serializes joins across instances. Pauses and settings changes are audited without invitation secrets.

`POST /api/v1/communities/{community_id}/reports` accepts a `reason` (1–1000 characters after trimming) and exactly one of `target_user_id` or `target_message_id`. The caller must be a community member; a reported user must be a member, and a reported message must belong to a channel the caller can view and read. `GET` on the same path requires `MANAGE_MEMBERS` and returns `{reports, next_cursor}` in oldest-first order. Optional `status` is `open` (default), `resolved`, or `all`; `kind` is `user`, `message`, or `all` (default); `limit` defaults to 50 and is bounded to 1–100. Pass `next_cursor` as `after` for the next page. `POST /api/v1/communities/{community_id}/reports/{report_id}/resolve` accepts a nonempty `resolution` (up to 1000 characters). `POST .../reports/bulk-resolve` accepts `report_ids` (1–50 distinct open IDs) and `resolution`; all reports must be accessible and open, or none are resolved. Every resolution records an audit event. Report and resolution notes are private to authorized reviewers. The queue exposes current message content and an `evidence_content` snapshot captured when a message is reported only to reviewers who can still view and read its channel. The snapshot is hidden after 90 days and an hourly bounded cleanup removes expired snapshot text; reports and resolution notes remain. Existing reports have no snapshot. Deleted messages reported after deletion have no snapshot.

## 15. Community bans

`POST /api/v1/communities/{community_id}/bans/{user_id}` accepts `duration_seconds` (null for permanent, otherwise 1–31,536,000 seconds). A manager can ban a lower-ranked member; owners can ban any other member. This removes the member and prevents rejoining while the ban is active. `GET /api/v1/communities/{community_id}/bans` requires `MANAGE_MEMBERS` and returns `{bans,next_cursor}`, oldest first. Use `kind=all|permanent|temporary`, case-insensitive username substring `search` (up to 64 characters), `limit` (1–100, default 100), and `after` from the preceding page's `next_cursor`. It returns only active bans. `DELETE /api/v1/communities/{community_id}/bans/{user_id}` removes a ban. Only owners can unban users who had a non-default role at the time of the ban; a ranked manager can unban a user who had only the default role. The ban and unban are audited. Expired bans stop preventing rejoining without requiring a cleanup job.

## 16. Community timeouts

`PUT /api/v1/communities/{community_id}/timeouts/{user_id}` accepts `duration_seconds` from 1 to 2,419,200 (28 days). Owners and appropriately ranked members with `MANAGE_MEMBERS` can apply timeouts to lower-ranked members. `GET /api/v1/communities/{community_id}/timeouts` requires `MANAGE_MEMBERS` and returns `{timeouts,next_cursor}` in expiry-time and user-ID order. It accepts `search` (case-insensitive username substring, up to 64 characters), `within_hours` (1–672), `limit` (1–100, default 100), and `after` from the preceding page. Only active timeouts are listed; expiry and filtering are evaluated at each request. `DELETE /api/v1/communities/{community_id}/timeouts/{user_id}` removes one. Only the owner can clear a timeout applied to someone who held a non-default role; ranked managers can clear those applied to default-role members. Timeouts prevent new sends and edits in community channels, including after leaving and rejoining. Previously accepted message retries remain idempotent. Direct messages, message deletion and reactions are not restricted. Both timeout changes are audited.

## 17. Channel slow mode

Channel managers can `GET` or `PUT /api/v1/communities/{community_id}/channels/{channel_id}/slow-mode`; PUT accepts `seconds` from 0 (disabled) to 21,600. The setting applies to text and forum channels and all members, including managers and owners. Each accepted message updates the member's last-send time, including while slow mode is disabled; an accepted retry does not reset it. New sends within the interval receive `SLOW_MODE` with HTTP 429 and a `Retry-After` header. The shared database and channel lock enforce the interval across server instances. Changing the setting is audited.

## 18. Voice call invitations

`POST /api/v1/conversations/{conversation_id}/voice-calls` starts a 45-second invitation for eligible direct or group conversation members when LiveKit is configured. Community channels, blocked users and non-members cannot be invited through this endpoint. `GET /api/v1/voice-calls` lists the current user's pending and missed invitations from the past seven days. `POST /api/v1/voice-calls/{call_id}/response` accepts `accepted`, `declined`, or `dismissed` (for missed calls). `GET /api/v1/voice-calls/{call_id}` shows the caller aggregate response counts; `DELETE` cancels an active invitation. Each transition rechecks authorization; accepted calls use the existing conversation voice-token endpoint. Recipient-scoped realtime hints accelerate refresh, while polling and reconnect recover missed hints. When Web Push is configured and enabled, an eligible recipient receives a content-minimal background alert unless their Do Not Disturb schedule is active; opening the alert rechecks the invitation through the authenticated API. Delivery is best-effort and may be delayed by the browser or push provider.

`GET /api/v1/conversations/{conversation_id}/voice-calls?limit=&before=` returns `{"calls":[...],"next_cursor":"..."|null}`, newest first, for invitations visible to the current member. `limit` is 1–100 (default 50); `before` is the opaque composite cursor `<created_at unix microseconds>_<call id>` from a previous `next_cursor`, ordered by `(created_at, id)`, so calls created while a client is paging never duplicate or skip older entries. A malformed cursor or out-of-range limit returns `400`. Each call carries the caller, timestamp, that member's status, and:

- `connected_at` and `duration_secs`: the audio session length, measured from when a second eligible participant (the caller or a recipient who accepted) joined the LiveKit room until the last participant left or the room finished. Both are `null` until a session is known to have connected and ended; an accepted call that nobody joined has no duration. The invitation's own `ended_at`/expiry is never used for this.
- `outcome`: `recipients`, `accepted` (usernames), `declined` and `no_answer` counts. Only current conversation members with no block in either direction with the viewer are counted or named.

`POST /webhooks/livekit` receives LiveKit room webhooks (`participant_joined`, `participant_left`, `room_finished`) for conversation rooms named `rustchat-conv-<conversation id>`, and `track_published` for those and for voice channel rooms (`rustchat-<channel id>`), which enforces the video limit. It is not session- or Origin-authenticated: the `Authorization` JWT must be signed (HS256) with the configured API secret, carry the configured API key as `iss`, be unexpired, and its `sha256` claim must match the exact request body; otherwise `401`. Body size is capped at 64 KiB; other rooms and events are acknowledged and ignored; processing is idempotent. LiveKit must be configured to send webhooks to this URL for durations to appear; without it history works but shows no durations. A background worker inserts a durable `missed_call` inbox notification for eligible unanswered recipients after expiry or cancellation, even if the recipient is offline. Concurrent workers deduplicate by recipient and call. Historical inbox backfill is limited to calls created within the last seven days.

## 19. Conversation list activity

`GET /api/v1/conversations` orders by `last_activity_at` (the time of the newest message, or creation time while the conversation is empty), newest first, with the conversation id as tie-breaker. The cursor is `<activity unix microseconds>_<conversation id>` and carries the sort key itself, so a conversation that receives a message while a client is paging cannot move the page boundary: pages never repeat an entry. A conversation that jumps to the top after the client has fetched page one is not returned by the later pages (it is above the cursor); clients reload the first page, which they already do on notification, focus, reconnect and after reading, to pick it up. The cursor format changed from a bare conversation id; only the first page (`limit=100`) is requested by the bundled web client.

Each entry also carries:

- `last_message`: `{sender_id, sender_username, sequence, created_at, text, has_attachments}` for the newest message the caller may see, or `null`. `text` is whitespace-collapsed and truncated to 120 characters and is `null` for attachment-only messages; file names are never included. Deleted messages are never previewed (the preview falls back to the newest remaining message), and edited messages show their current text. Messages from a sender the caller has a block relationship with, in either direction, are skipped.
- `unread_count`: messages from other members after the caller's read cursor, excluding the caller's own messages, deleted messages and blocked senders, capped at 100 (clients show `99+`). Deleting a message therefore lowers the count, and a deletion never changes list order because `last_activity_at` only moves forward. Single-conversation reads (`GET /conversations/{id}`, create responses) do not include these fields.

Previews and counts are read from the database on each list request. For new top-level group messages, and edits or deletions in direct and group conversations, members receive a content-free `conversation.activity` hint without subscribing to the conversation. Thread-only replies and community channels do not generate this hint. The web client coalesces refreshes over 800 ms and also refreshes after reads, notifications, focus and reconnect and every 30 seconds while visible. Hints use the bounded cross-instance event bus and are best effort; polling and reconnect recover from missed hints. They do not create inbox items or push alerts and do not disclose message text or a conversation ID.

## 20. Message search

`GET /api/v1/search/messages` finds messages the caller may read. It requires a session and returns `{"results":[...],"next_cursor":"..."|null}`, newest first.

| Query parameter | Meaning |
|---|---|
| `q` | Required text, trimmed, 2 to 100 characters. Matched case-insensitively as a substring (so partial words and languages written without spaces work); `%`, `_` and `\` are matched literally |
| `conversation_id` | Only this conversation or channel. A conversation the caller cannot read simply returns nothing, so it cannot be probed |
| `from` | Only messages from this username (case-insensitive) |
| `since`, `until` | RFC 3339 instants; `since` is inclusive, `until` exclusive, and `since` must not be after `until` |
| `limit` | 1 to 50, default 20 |
| `before` | Opaque cursor from `next_cursor`: `<created_at unix microseconds>_<message id>`, ordered by `(created_at, id)`, so messages sent while a client is paging cannot repeat or skip an entry |

Each result has `message_id`, `conversation_id`, `conversation_kind` (`direct` or `group`), `conversation_name` (named groups), `channel` (`id`, `name`, `community_id`, `community_name` for community channel messages, otherwise `null`), `sequence`, `thread_root_id` (the thread root when the message is a thread reply, otherwise `null`; open that thread to see it), `sender_id`, `sender_username`, `created_at`, `edited_at` and `snippet`: the text around the first match, with whitespace collapsed and `…` where it was cut. A malformed or out-of-range parameter returns `422 INVALID_SEARCH` (a malformed `conversation_id` returns `400`).

Access is the same rule message history uses: the caller must be a conversation member and, for community channels, must still hold the read permission. Deleted messages are never found, edited messages are found by their current text, and messages from a sender the caller has a block relationship with, in either direction, are skipped. Attachment file names are not searched. The ordinary per-user read rate limit applies. Search does not cover end-to-end encrypted content; RustChat has none today.

Matching uses a PostgreSQL trigram index (`pg_trgm`, migration `0044_message_search.sql`). The newest matches are returned first, so very broad two-character searches in a large history are the slowest case; the page size is capped at 50.

## 21. Incoming webhooks

An incoming webhook lets another system post into one community text channel by calling a secret URL. Voice channels cannot have webhooks.

**Managing webhooks** needs the session cookie, an allowed `Origin` and the manage-channels permission; anyone else, including a plain member, receives `404`.

| Method and path | Success | Notes |
|---|---|---|
| `GET /api/v1/communities/{id}/channels/{channel_id}/webhooks` | `200 {"webhooks":[{"id","channel_id","name","created_by","created_at","last_used_at"}]}` | Never includes secrets |
| `POST /api/v1/communities/{id}/channels/{channel_id}/webhooks` | `201 {"webhook":{...},"token":"...","url_path":"/api/v1/webhooks/{id}/{token}"}` | Body `{"name":"Deploy bot"}`, 1 to 80 characters after trimming, no control characters (`422` otherwise). The token is returned only here; only its SHA-256 digest is stored |
| `DELETE /api/v1/communities/{id}/channels/{channel_id}/webhooks/{webhook_id}` | `204` | The URL stops working immediately; messages it posted stay |

**Posting** is `POST /api/v1/webhooks/{webhook_id}/{token}` with body `{"content":"text"}` (1 to 4,000 characters like any message; unknown fields are rejected; the request body is capped at 64 KiB). It accepts an optional `allowed_mentions` array of up to 20 distinct user UUIDs. Only listed users actually named in the content and currently able to read the channel are mentioned; omission preserves the old no-notification behavior. Mutes and mention preferences apply; DND suppresses push. It needs no cookie and no `Origin`, because the secret in the path is the credential. It answers `201 {"message_id":"...","sequence":N}`. A malformed ID, an unknown webhook, a wrong secret and a deleted webhook or channel all return the same `404`.

Behaviour of a webhook message:

- It is an ordinary channel message with a sequence number, delivered to readers by the normal realtime events, history and search. `sender_id` is `null` and `webhook_name` holds the webhook's name as it was when posted. Search results carry `sender_id: null` and the name in `sender_username`. Clients must handle a `null` sender (the web client shows the name with a "Bot" badge).
- It only mentions channel-readable users whose UUIDs are explicitly supplied in `allowed_mentions` and whose usernames occur in the content; by default it mentions nobody.
- Nobody can edit it as the author. Moderators with message-management permission can delete it like any message.
- Read-only channels still accept webhook posts, since a manager chose to create the webhook.

**Limits.** Each webhook shares the per-user message budget (60 per minute by default, `RUSTCHAT_MESSAGE_SEND_LIMIT`) but counts it separately, so one noisy integration cannot starve another. The budget is spent only after the secret has been checked. A request with a wrong secret spends the caller's per-network failed-authentication budget (`RUSTCHAT_UNAUTHENTICATED_LIMIT`) and receives `429` once that is used up.

Creating, rotating and deleting webhooks are written to the community audit log as `webhook.created`, `webhook.rotated` and `webhook.deleted`. The secret is never logged.

## 22. Threads

A thread is a side conversation attached to a top-level message in a community text channel, direct message or group conversation (ADR 0018). Voice channels do not support threads; unavailable roots return `404`.

- **Posting.** `POST /api/v1/conversations/{id}/messages` accepts an optional `thread_root_id`. The root must be a top-level message in the same conversation and the caller needs the same access as for an ordinary message. A reply cannot itself be a root (no nesting), a root in another conversation is `404`, and slow mode, bans, timeouts, read-only channels and rate limits apply exactly as for channel messages. Retries with the same `client_message_id` are idempotent, and the fingerprint covers the root. `reply_to_message_id` (a quote) may still be sent alongside.
- **Channel history.** `GET /api/v1/conversations/{id}/messages` returns top-level messages and thread replies with `also_in_channel: true`. A root carries `reply_count` and `last_reply_at`. The envelope also has `thread_unread`, an object mapping the root id of each thread the caller follows to the number of replies by others they have not read (roots with nothing unread are omitted).
- **Reading a thread.** `GET /api/v1/conversations/{id}/messages/{root_id}/thread?limit=&before_sequence=` returns `{root, replies, next_before, read_sequence, unread_count}`. Replies are returned newest first in pages bounded like message history; pass `next_before` as `before_sequence` for older ones. `read_sequence` is null for a caller who does not follow the thread. A message that is not a thread root, or a channel the caller cannot read, is `404`.
- **Marking read.** `PUT /api/v1/conversations/{id}/messages/{root_id}/thread/read` with `{"sequence": n}` returns `{"sequence": n}` and marks thread-reply notifications up to that sequence read. It never moves the channel read cursor.
- **Following.** The root author, reply authors and mentioned members follow automatically unless they have explicitly unfollowed. `PUT /api/v1/conversations/{id}/messages/{root_id}/thread/follow` accepts `{ "following": true }` or `{ "following": false }` and returns 204. The thread response includes `following`. Unfollowing preserves the read position and prevents later automatic following until the user follows again. Access requires channel membership and read permission.
- **Notifications.** A reply creates a `thread_reply` notification for each follower other than its author, subject to channel access, blocks, conversation mutes and the message/mention preferences. A mention inside a thread produces this one notification instead of a separate `mention`. Each `thread_reply` item in `GET /api/v1/notifications` has `thread_root_id` so a client can open the thread. Webhook posts never start or join threads.
- **Realtime.** A reply is delivered as an ordinary `message.created` (and later `message.updated` / `message.deleted`) event with `payload.thread_root_id` set and `reply_count` / `last_reply_at` reflecting the root; it uses the channel's sequence numbers, so existing resynchronization still works. Clients add such a message to the channel timeline only when `also_in_channel` is true. After each such event the server also sends `thread.updated` (`version` 1, `payload.thread_root_id`) so clients can refresh the root's reply summary and an open thread. Old clients ignore both the new fields and the new event type.

Thread search accepts `thread=only` or `thread=exclude` and an optional `thread_root_id` UUID. Combining a specific root with `thread=exclude` is invalid. Existing membership and channel permission filtering applies. Threads are also available in direct and group conversations; membership and the normal send/block rules apply. Both members of a direct conversation automatically follow on its first thread reply unless they previously unfollowed.

A community text-channel thread reply may set `also_in_channel: true` on send. The same message and sequence appear in both the thread and channel history; edits and deletions apply to both. The flag is returned in message DTOs and realtime payloads and is included in idempotency validation. It is rejected on top-level messages and in private conversations. Channel and thread read positions remain separate.

**Followed-thread inbox.** `GET /api/v1/threads?limit=20&before=<cursor>` returns `{threads, next_cursor}`; the page limit is 1-50, default 20. Each item includes `root_id`, `conversation_id`, optional `community_id`, `conversation_name`, a truncated `preview`, `activity_at` and `unread_count`. Results order unread threads first, then latest activity and root ID descending. The opaque cursor contains those sort keys; because unread status and activity can change while paging, refresh from the first page for a current view. Membership and channel read permission are rechecked; blocked authors and deleted roots do not expose their content. The web inbox refreshes on local thread events, notifications, reconnect, focus and a five-second fallback while the inbox is open and the page is visible.

## Forum channels

A forum channel holds titled posts. A post is a top-level message with a title, and its replies are that message's thread, so reading, following, unread counts, notifications, search, editing and deleting work as described under Threads. Permissions, read-only, timeouts, slow mode and spam controls apply to posts and replies as they do to text messages. Incoming webhooks cannot post to a forum.

- `GET /api/v1/channels/{id}/posts?sort=activity|newest&limit=&before=` returns `{posts, next_cursor}`; `activity` (the default) is the last post or reply, the limit is 1 to 50 (default 20), and `before` is the previous `next_cursor`. Each post is `{message, title, closed, can_close, last_activity_at, unread_count}`. Posts by blocked users and deleted posts without replies are omitted.
- `POST /api/v1/channels/{id}/posts` with `{client_message_id, title, content}` returns `201 {post}`. The title is 1 to 120 characters on one line; surrounding space is removed. A retry with the same id returns the same post, and reusing the id with another title is `409`. It is rate limited like message sending.
- `GET /api/v1/channels/{id}/posts/{message_id}` returns `{post}`; `unread_count` is always 0 here.
- `PUT /api/v1/channels/{id}/posts/{message_id}/closed` with `{"closed": true|false}` returns `204`. The author may close their post and reopen what they closed; members with manage messages may close or reopen any post, and only they can reopen one they closed. Anyone else gets `404`. Acting on another member's post is audited, and the post's message is sent as `message.updated`.

Replying to a closed post returns `409 POST_CLOSED`. Sending to a forum conversation without `thread_root_id` returns `422 INVALID_POST`, so a post can only be made with a title. A channel that is not a forum, or cannot be read, is `404`. A post itself cannot carry attachments or a draft, its title cannot be edited, and there are no tags; replies support attachments and drafts.

## Community spam controls

`GET` and `PUT /api/v1/communities/{id}/spam-settings` require `MANAGE_COMMUNITY` and use `{message_limit,new_member_limit,new_member_hours,mention_limit,duplicate_limit}`. All limits default to zero (disabled); `new_member_hours` defaults to 24. Message and duplicate limits count a member's accepted channel and thread messages across the community in a rolling minute. A zero new-member limit uses the regular limit. New members are those who joined less than `new_member_hours` ago. The mention limit counts distinct resolved conversation members per message, including edits. Duplicate text is trimmed and lowercased; attachment-only messages are not treated as duplicates. Duplicate checks apply to sends and changed edits, counting distinct other messages from the same member within the rolling minute. An unchanged normalized edit is allowed and does not extend the window. Recent accepted edit hashes also prevent a sender from evading the rule by editing a message again; these checks are not a general-purpose spam classifier. Accepted idempotent retries do not consume quota. A blocked attempt returns HTTP 429 `SPAM_BLOCKED` with a reason. Blocked attempts and settings changes are visible in the community audit log, without message content; repeated identical block reasons are coalesced for one minute per member. Rate controls apply to human channel messages and thread replies. Community duplicate and mention limits also apply to webhook posts, scoped per webhook; private-conversation duplicate limits are configured separately.

Text and PDF previews use the existing authorized download endpoint, then fetch the forced-attachment bytes in the web client. Text is rendered as escaped UTF-8 up to 256 KiB; PDFs up to 10 MiB are signature-checked and shown using a temporary PDF blob and the browser PDF viewer. Downloads remain attachment-disposition, and image preview authorization is unchanged.


## Outgoing webhooks

Set `RUSTCHAT_OUTGOING_WEBHOOK_KEY` on every backend instance to the same 64 hexadecimal characters to enable this optional feature. Community managers with `MANAGE_COMMUNITY` can create and list `POST/GET /api/v1/communities/{community_id}/outgoing-webhooks`, update or delete `PUT/DELETE .../{webhook_id}`, and page `GET .../{webhook_id}/deliveries?before=<delivery_id>` (50 rows, `next_cursor`). Creation accepts `name`, an HTTPS `destination` and `events` drawn from `message.created` and `member.joined`; it returns `webhook` and a one-time `secret`. Updating accepts `enabled` and `events`. Lists expose only the destination host, never its path, query or secret. Pausing or removing an event cancels its queued deliveries; a request already in flight can still complete.

Each JSON delivery has stable `id`, `event`, and `data` fields. Message events contain only message, conversation and community IDs and sequence; member events contain user and community IDs. The `X-RustChat-Delivery` header is the event ID, and `X-RustChat-Timestamp` is the Unix time in seconds. Decode the one-time secret as unpadded base64url; compute HMAC-SHA256 over the ASCII timestamp, a literal period and the exact request body. `X-RustChat-Signature` contains `v1=` followed by the unpadded base64url MAC. Receivers should verify it in constant time, reject old timestamps, and deduplicate delivery IDs. A 2xx response succeeds; other results retry after 1, 5, 15 and 60 minutes, then show failed. Delivery is at least once.

DNS is checked on every attempt, public addresses are pinned, proxy use and redirects are disabled, and TLS is verified. Private and reserved destinations are rejected. Limit 10 integrations per community and 10,000 pending events each; excess events are counted in `dropped_events`. Pending entries expire after seven days and completed history after 30 days. A bounded cleanup runs on each worker. Full message bodies and attachment names are never sent.

Incoming webhook URL rotation is `POST /api/v1/communities/{community_id}/channels/{channel_id}/webhooks/{webhook_id}/rotate`; manage-channels permission is required. It returns a replacement URL once, immediately invalidates the previous secret, retains message history and records an audit entry. Community mention and duplicate limits also apply to webhook posts, with blocked attempts audited without message content.

`GET /api/v1/communities/{community_id}/members/{user_id}/moderation-history` requires manage-members permission and returns `{entries,next_cursor}`, newest first, with `before` and `limit` (1–100, default 50). It combines reports, resolution events, bans, timeouts, removals and spam-block summaries without message content. Reported-message attribution requires the message row to remain available.

History also accepts `category` (`all`, `reports`, `bans`, `timeouts`, `removals`, `spam`), `since` (inclusive) and `until` (exclusive) as RFC 3339 instants; `since` must precede `until`. Entries include `actor_username` for moderator actions; it is null for filed reports and automated spam blocks. Resolution entries include the resolution text.

`GET /api/v1/communities/{community_id}/moderation/members` requires manage-members and searches current members plus anyone with a moderation record there (ban, timeout, removal, report, spam block or note). It accepts `q` (up to 32 characters), `limit` (1-100, default 50) and the `after_username`/`after_id` cursor, and returns `{members: [{id, username, status}], next_cursor}` where `status` is `member`, `banned` or `former`.

`GET /api/v1/communities/{community_id}/moderation/repeat-offenders` requires manage-members and lists members with at least three events in the last `days` (7, 30 or 90; default 30), most recent first, with `before` and `limit` (1-100, default 50). It returns `{members, minimum_events, next_cursor}`; each member has `id`, `username`, `status`, `open_reports`, `resolved_reports`, `reporters` (distinct people), `blocked_attempts`, `timeouts`, `bans`, `removals` and `last_event_at`. Events are reports, bans, timeouts, removals and spam-block records; blocked attempts of the same kind within a minute form one record and count once toward the threshold. Reversals are not counted. The caller and deleted accounts are never listed. Resolved reports are not necessarily upheld, so the counts are not a score.

Timeout suggestions are opt-in and advisory; the server never applies one.

- `GET`/`PUT /api/v1/communities/{community_id}/escalation-settings` require manage-community: `{enabled, block_threshold (2-100), window_hours (1-720), timeout_minutes (1-40320)}`. Defaults are off, 3, 24 and 60. Changes are audited.
- `GET .../moderation/suggestions` requires manage-members and returns `{enabled, window_hours, timeout_minutes, members}`, at most 50, each with `id`, `username`, `block_records`, `blocked_attempts` and `last_blocked_at`. A member appears when their spam-block records in the window reach the threshold. Only members the caller may time out are listed, and not those already timed out. Blocks made before the last timeout or dismissal no longer count.
- `POST .../moderation/suggestions/{user_id}/dismiss` returns 204; it records `escalation.dismissed` only when that suggestion is currently visible to the caller. Applying a suggestion uses the ordinary timeout endpoint.

Moderator notes live under `/api/v1/communities/{community_id}/members/{user_id}/notes` and require manage-members. Nobody can read, write or delete notes about themselves.

- `GET .../notes` returns `{notes: [{id, author_username, body, created_at, can_delete}], next_cursor}`, newest first, with `before` and `limit`.
- `PUT .../notes/{note_id}` with `{"body": "..."}` (1-2000 characters after trimming) returns 204. The client chooses the UUID: repeating the same request succeeds without a duplicate, and reusing the ID with different content returns 409. The member must be current or have a moderation record. A member can hold 100 notes per community (409 `NOTE_LIMIT`).
- `DELETE .../notes/{note_id}` is limited to the note's author or the community owner.

Refusals return 404. Additions and deletions are recorded in the community audit log with identifiers only, never note text.

`RUSTCHAT_PRIVATE_DUPLICATE_LIMIT` (0–100, default 0/off) optionally limits repeated identical messages per sender across direct and group conversations during one minute, including changed edits. Accepted idempotent retries bypass the limit. Short-lived normalized text hashes are kept for detection; no private message content is copied to moderator audit logs. Set the same value on all replicas.

## Community member search

`GET /api/v1/communities/{community_id}/members/search` lists community members for current members. Optional parameters are `q` (case-insensitive literal username substring, up to 32 characters), `role_id`, `status` (`all` or `timed_out`), `limit` (1–100, default 50), and the paired `after_username` and `after_id` values returned in `next_cursor`. The response contains `members`, `next_cursor`, and `can_manage_members`. Each member has the standard user fields and `timed_out`; the latter is null for callers without `MANAGE_MEMBERS`. Filtering by timeout requires that permission. Membership and permissions are rechecked on each request. Results are ordered by username and ID; changing a username between requests can move a member across the cursor. The existing members endpoint remains available.

## Unsent attachments

`POST /api/v1/conversations/{conversation_id}/attachments` accepts optional `draft` (default false) and `thread_root_id`. A draft upload belongs to the caller's unsent message for that conversation or thread, with at most 10 per composer. `GET /api/v1/conversations/{conversation_id}/draft/attachments?thread_root_id=` returns `{attachments}`, the caller's own finished, unexpired draft files, oldest first; nobody else can list them. Sending a message with their ids, or `DELETE /api/v1/attachments/{id}`, removes them from the draft. There is no realtime event; clients refresh on open, focus, reconnect and periodically.

Every finished but unsent upload, draft or not, now expires 24 hours after completion and can no longer be sent. The cleanup job also removes unsent files whose owner is no longer a member or can no longer view the channel, usually within a minute.
