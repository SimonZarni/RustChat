# RustChat Security Requirements

## 1. Purpose and status

Security is a core design requirement for RustChat. This document records baseline requirements and intended controls. It is not a security certification or a claim that unimplemented controls already exist.

Security-sensitive features must be reviewed and tested before release.

## 2. Security principles

- Enforce authorization on the backend for every protected operation.
- Use established cryptographic protocols and maintained implementations.
- Minimize collection and retention of sensitive data.
- Use least privilege for services, credentials and administrators.
- Apply safe resource limits to resist abuse and denial of service.
- Keep secrets out of source control, logs and client-visible errors.
- Document threat assumptions and limitations honestly.

## 3. Authentication and passwords

- Hash passwords with Argon2id using parameters appropriate to the deployment and current guidance.
- Never store plaintext or reversibly encrypted passwords.
- Use secure session identifiers generated with a cryptographically secure random source.
- Support session revocation and expiration.
- TOTP two-step verification is implemented (optional, enabled by a server key); WebAuthn remains a candidate for later.
- Apply rate limits and abuse controls to authentication endpoints.
- Avoid account-enumeration leaks in public authentication responses.

## 4. Web session security

For browser clients:

- Use Secure, HttpOnly and appropriately configured SameSite cookies.
- Apply CSRF protection to state-changing cookie-authenticated requests.
- Configure strict CORS policies.
- Use a Content Security Policy and safe output rendering to reduce XSS risk.
- Production Caddy responses use an enforcing, self-hosted-script CSP, framing protection, no-sniff and no-referrer headers, a browser Permissions Policy, and COOP. The Rust API, health checks and webhook routes independently return a restrictive API CSP, no-sniff and no-referrer. See [ADR 0017](adr/0017-security-headers-and-content-security-policy.md). Vite development does not enforce the production CSP; CSP reports, Trusted Types and SRI are not configured. CSP is defense in depth and does not replace safe output rendering.
- Report queues and bulk resolution require community `MANAGE_MEMBERS`; bulk changes are atomic and audit each resolved report. Reported message content and the report-time snapshot are returned only while the reviewer can read the channel. Snapshot text expires after 90 days and is purged by the server cleanup; backups require their own retention policy. Spam-block summaries contain the reason and count, never the attempted message text.
- Join protection is configured with `MANAGE_COMMUNITY`, disabled by default, and enforced under a per-community database lock. It records successful joins in a short rolling window without invitation secrets. A valid invitation can trigger a temporary community-wide pause; existing members' retries remain available. This is a rate-control measure, not proof that a join is legitimate.
- Ban filters and pages require `MANAGE_MEMBERS` on every request; the cursor and username filter do not grant access. Monitoring endpoints and exporter services remain on the private Compose network, and the Alertmanager receiver configuration should be stored outside the repository with restricted permissions.
- Timeout filters and pages also recheck `MANAGE_MEMBERS` for each request. Cursor values and username filters do not grant access to a community.
- Authenticated object-storage health uses a bounded signed bucket request with the configured credentials; only a success/failure gauge is exposed on the private metrics endpoint, never credentials, bucket names or provider error details.
- Rotate session identifiers after authentication and privilege changes.
- Revoke sessions after logout, credential changes and administrative revocation as appropriate.

For desktop clients, store credentials using supported operating-system secure storage facilities rather than plaintext application files.

## 5. Authorization

- Check authorization on the backend for every resource and action.
- Scope database lookups to the authenticated principal and authorized resource.
- Prevent IDOR/BOLA vulnerabilities; knowing a UUID must not grant access.
- Recheck permissions for WebSocket subscriptions and sensitive events.
- Handle membership removal and role changes so stale connections do not retain access.
- Test both allowed and denied cases.

## 6. WebSocket security and resource controls

Drafts are private to the authenticated account and require current conversation membership and channel visibility. A supplied account ID must match the session to prevent a stale tab from writing into another signed-in account. Drafts are stored as plaintext on the self-hosted server and in browser storage, and are included in database backups. Conflict recovery copies remain in browser storage until explicitly discarded; users sharing a computer should use separate browser profiles.

Quote targets in drafts are validated against the conversation and blocked users. The shared-files list requires current membership and channel read permission, excludes deleted messages and blocked senders, and exposes storage usage only for the requesting account. Its results are bounded and do not contain signed download URLs; normal attachment download authorization still applies.

Notification history and selected read operations are scoped to the authenticated recipient. Bulk updates accept at most 100 distinct IDs and fail atomically when any ID is unavailable to that user. Filters and cursors do not broaden that access.

Pinned-message reads require current conversation and channel access and hide blocked senders. In community channels, pin changes additionally require `MANAGE_MESSAGES`; in private conversations any current member may manage pins. Message IDs are checked against the parent conversation, and realtime pin hints contain no message content. Community audit entries identify the actor, channel and message but do not copy its text.

- Require authentication.
- Validate browser origins according to deployment configuration.
- Enforce message-size, connection, subscription and rate limits.
- Use bounded outbound queues and backpressure.
- Handle slow consumers without unbounded buffering.
- Revalidate or close connections when sessions are revoked.
- Do not accept client-supplied identity or permission claims as authoritative.

## 7. Database and application security

- Use parameterized SQL queries.
- Use least-privilege database accounts.
- Validate input at trust boundaries.
- Avoid leaking internal errors to clients.
- Protect against SQL injection, SSRF, request smuggling and resource exhaustion.
- Keep dependencies updated and review security advisories.
- Do not commit secrets or production data.

## 8. File and attachment security

- The implemented upload flow enforces a configurable per-file limit (25 MiB by default, maximum 100 MiB) and per-user ready-file quota (2 GiB by default). The API checks conversation membership and message association; download URLs are issued only to current members.
- The client MIME type is checked against a supported set and content signatures are inspected on completion. Files are stored under generated opaque keys, never their supplied filenames. Downloads are forced as attachments with `application/octet-stream`. Completion copies the staged object (the presigned upload URL outlives the first check), re-verifies size and signature on the copy, and, when ClamAV is configured, scans that copy before the file becomes visible; infected files are deleted and an unavailable scanner blocks completion (fail closed). Without `RUSTCHAT_CLAMAV_ADDR` files are not malware-scanned. Image thumbnails are limited to signature-verified PNG, JPEG, GIF and WebP images served by short-lived signed URLs from the object-store origin, never from the application origin; SVG is never rendered inline. On demand, the web client fetches authorized attachment bytes and renders bounded UTF-8 text as escaped React text, or creates a PDF-typed blob and uses the browser's PDF viewer; see ADR 0019. Object storage still serves downloads as attachments. The document CSP allows blob frames for this feature, and the PDF viewer security boundary depends on the browser. Scanning does not cover files uploaded before it was enabled, and ClamAV detection is not a guarantee.
- Upload and download URLs are short-lived bearer credentials. Uploads first target a staging key; completion checks the object size and signature before promoting it to a final key. A browser may still use an issued staging URL until it expires, even after the client cancels. The server claims expired pending rows every minute, deletes staging and final objects, and purges metadata only after both deletes succeed. Failed deletions are retried; configure object-store lifecycle cleanup for the staging prefix as a secondary safeguard.
- Unsent files are private to their uploader. They expire 24 hours after upload, can no longer be sent once expired, count against the uploader's quota, and are removed after the uploader loses access to the conversation.
- Keep the S3-compatible bucket private, limit credentials to the application bucket, and configure CORS only for the exact RustChat web origin and required `PUT`/`GET` methods and headers. The signed object-store endpoint is browser-facing and must use HTTPS in secure-cookie deployments.
- Object storage is separate from PostgreSQL. `backup-full.ps1` and `restore-full.ps1` stop the server and coordinate bucket and database snapshots. Restore requires an empty bucket and leaves the API stopped if either half fails. The S3 copy/restore flow was checked against local Garage; production-provider recovery still requires an operator rehearsal.

## 9. Encryption in transit and at rest

- Require TLS for production HTTP and WebSocket traffic.
- Protect backups, disks and object storage using appropriate encryption-at-rest controls.
- Manage encryption keys separately from the data they protect.
- Define key rotation and recovery procedures.

TLS protects data in transit between endpoints; it does not by itself provide end-to-end encryption.

## 10. End-to-end encryption (planned milestone)

E2EE must be designed and implemented as a dedicated security project.

- Do not invent cryptographic algorithms or protocols.
- Evaluate established protocol families and maintained implementations. Signal-style protocols may suit 1:1 messaging; MLS (RFC 9420) is a candidate for group messaging.
- Audit maintenance, security review, platform support and licence before selecting an implementation.
- Define identity keys, device keys, device verification, forward secrecy, membership changes, key rotation, new-device enrollment and recovery.
- Consider encrypted attachments, local storage, multi-device synchronization and metadata leakage.
- Design server behavior so it stores and routes ciphertext without access to message decryption keys, where the selected protocol supports that model.
- Treat voice/media E2EE separately. WebRTC transport encryption through an SFU does not automatically mean the SFU cannot access media.
- Document product trade-offs such as search, moderation, reporting, push previews and account recovery.

Do not advertise RustChat as E2EE until the complete key lifecycle and relevant threat model have been implemented, tested and independently reviewed.

## 11. Audit logging and privacy

- Record security-relevant administrative actions and authentication events where appropriate.
- Do not log passwords, access tokens, private keys, encryption secrets or private message contents.
- Define retention and access controls for audit logs.
- Minimize personal data in telemetry and error reporting.
- Notification records and realtime hints omit message text; inbox reads are scoped to the recipient and notifications from blocked users are hidden.
- Per-conversation notification settings are readable and writable only through the caller's current conversation/channel visibility; message and mention preferences are enforced in the message transaction and do not suppress message delivery.
- Web Push subscriptions are owner-scoped, limited to ten per account, and accept only HTTPS endpoints from known browser push services to prevent using the server as an arbitrary URL fetcher. Subscription endpoints and encryption keys are never returned by the API; push content is generic and contains no message text.

- Incoming webhook URLs are bearer credentials for posting into one channel. The secret is 256 bits from the operating system's random source, shown once, and stored only as a SHA-256 digest. Wrong, unknown and deleted webhooks are indistinguishable (`404`), the secret is checked before any per-webhook budget is spent, failures count against the caller's network, and webhook posts mention only explicitly allowlisted users who can read the channel. Only members with the manage-channels permission can create, list, rotate or delete them, and creation, rotation and deletion are audited. A leaked URL lets an attacker post into that channel until it is rotated or deleted, so treat it like a password and rotate it if exposed; rotation immediately revokes the old URL. Incoming webhook posts do not make the server fetch a URL.
- Threads add no new permission. Every thread read, reply, read marker and unread count re-checks conversation membership and, for channels, its read or send permission in the same query as the operation, and a root, reply or thread id from another conversation or community is answered with the same `404` as an unknown one, so ids cannot be used to probe or cross channels. Thread notifications go only to members who follow the thread, still hold read access, have neither blocked nor been blocked by the replier and have not muted the conversation.

## 12. Threats to test

At minimum, consider:

- SQL injection and unsafe query construction.
- XSS and CSRF.
- IDOR/BOLA and privilege escalation.
- Friend request ownership and block bypass through profile, presence, direct-message, and group-member entry points.
- WebSocket hijacking and unauthorized subscriptions.
- Replay and duplicate operations.
- Malicious uploads and unsafe previews.
- SSRF and unsafe URL fetching.
- Brute force, spam and denial of service.
- Session theft and improper revocation.
- Secret leakage through logs, errors, backups or configuration.
- Incorrect E2EE device and group-key lifecycle behavior.

## 13. Vulnerability reporting

Private vulnerability reporting is enabled through GitHub; the process and expectations are in [.github/SECURITY.md](../.github/SECURITY.md). Do not ask reporters to publish exploitable vulnerabilities before maintainers have had a reasonable opportunity to investigate and coordinate a fix. Before a stable release, add a monitored contact that does not depend on one GitHub account and define response targets.

## 14. Related documents

- [Architecture](ARCHITECTURE.md)
- [Database](DATABASE.md)
- [API and realtime protocol](API_AND_REALTIME.md)

Community spam policy is enforced server-side for human text-channel sends and edits. The member row serializes rate and duplicate checks across instances. Duplicate checks cover sends and changed edits; accepted edit hashes are stored without text for a one-minute detection window and removed by a bounded periodic cleanup. Block audit records include actor, conversation and reason, without message content, and repeated same-reason records are coalesced. These community controls are optional. Webhook posts also use the community mention and per-webhook duplicate limits; private-conversation duplicate limits are configured separately.

Outgoing webhooks are managed by community users with `MANAGE_COMMUNITY`, and disclose message/channel IDs and member IDs, never message text. Destinations are encrypted at rest and signing secrets are derived from a separately configured instance key. Delivery rejects private/reserved addresses, checks all DNS answers and pins approved addresses; proxies and redirects are disabled and HTTPS certificates are validated. Protect and back up the key separately. Receivers must validate timestamps and deduplicate IDs. In-flight deliveries cannot be revoked. See ADR 0020.

Private-conversation duplicate detection is optional and defaults off. When enabled, one-minute normalized text hashes are stored in PostgreSQL and cleaned in bounded batches; hashes can be guessed and are sensitive, including in backups. Only the sender gets enforcement feedback. Private message text and hashes are not added to moderator audit entries. Webhook duplicates use the community duplicate limit, scoped to the webhook.

Community member search requires current membership. Active timeout status and timeout filtering require `MANAGE_MEMBERS`; cursor values and role filters never grant access.

Member role assignments can be read only with `MANAGE_MEMBERS`; saved channel overrides can be read only with `MANAGE_CHANNELS`. Both reads verify that the target belongs to the requested community and return the uniform not-found response for unauthorized or missing targets.

Moderator notes, the moderation member search, repeat-problem summaries and timeout suggestions require `MANAGE_MEMBERS` on every request. Nobody can read, write or delete notes about themselves. Notes are sensitive personal data and are included in database backups. Timeout suggestions are off by default (enabling them requires `MANAGE_COMMUNITY`), list only members the caller may time out, and never apply a timeout by themselves.
