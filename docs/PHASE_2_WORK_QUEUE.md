# Phase 2 work queue

This is the agreed queue for work after synchronized text drafts. Items are
proposed until verified against the current implementation, implemented and
tested. Update the checkboxes and record relevant commits and checks as work is
completed. Public deployment and manual checks are deferred; local services or
mocked dependencies can be used. Desktop packaging and native integrations are
also deferred.

**Status (2026-12-08): every Phase 2 item below is done.** Bot accounts remain
for Phase 3.

## Recommended order

1. **Draft reliability and reply targets** — finish the recent draft work and
   address potential loss or confusing conflicts before expanding it.
2. **Shared files** — make existing attachments easier to find and understand.
3. **Notification improvements** — improve management of the existing inbox.
4. **Community administration** — make existing member and permission controls
   easier to use.
5. **Moderation notes and history search** — give moderators better context.
6. **Repeat-offender summaries and escalation** — build on that context; prefer
   reviewable recommendations before any automatic enforcement, with an
   explicit configuration and audit trail for any automatic action.
7. **Staged attachment drafts** — evaluate and implement after deciding access,
   expiration, storage costs and cleanup behavior.
8. **Full regression and local integration/recovery tests** — run relevant
   focused tests with each change; complete the full checks when the workstation
   has sufficient memory and the local dependencies are available. These checks
   may also be run earlier whenever practical.

## Tracking checklist

### Draft improvements

- [x] Synchronize the selected quote-reply target.
- [x] Improve handling when someone types a new draft while an earlier message
  is being sent. Text preservation already has focused test coverage; check
  for unnecessary conflicts and other gaps before changing behavior.
- [x] Decide access, expiry, retention and cleanup for staged attachments, then
  implement synchronization if the decision supports it. Decided: private to the
  owner, kept 24 hours, counted against their storage limit, deleted when they
  lose access to the conversation.

### Attachment management

- [x] Provide a shared-files view for a conversation or channel.
- [x] Filter files by type and open the original message.
- [x] Show clearer storage usage and quota information.

### Notification improvements

- [x] Add bulk actions, including marking notifications read, where missing.
- [x] Improve notification history and filtering.
- [x] Add community-level defaults or make individual conversation controls
  clearer, after checking existing settings and choosing the useful gaps.

### Community administration

- [x] Improve member search and filtering (username, role and active timeout).
- [x] Explain role and channel permissions more clearly.
- [x] Make role assignment and permission management easier.

### Moderation improvements

- [x] Add permission-controlled moderator notes on members.
- [x] Improve member and moderation-history search.
- [x] Provide clearer summaries of repeat offenders and blocked attempts.
- [x] Add configurable escalation after repeated violations, including
  authorization, safe defaults, feedback and audit records. Delivered as suggestions only, triggered by spam blocks and off by default; no automatic enforcement.

### Automated regression

- [x] Run the complete frontend and Playwright suites when sufficient memory is
  available; investigate and fix failures.
- [x] Run the ignored attachment integration test against a local
  S3-compatible service.

On 2026-12-08 the PostgreSQL-backed backend workspace run passed 353 tests with
one S3-dependent test ignored (it passed separately), and CI passed on `main`.
See [phase status](PHASE_STATUS.md) for the current evidence and limitations.

### Local integration and recovery

- [x] Exercise attachment uploads, downloads and restores with local object
  storage.
- [x] Exercise optional malware scanning with a local scanner.
- [x] Test monitoring rules and alert delivery to a local receiver.
- [x] Test LiveKit calls across local clients and verify webhook handling.

Local tests do not replace production-network and production-service validation.

## Later: bot accounts (Phase 3)

- [ ] Design and implement bot identities and lifecycle management, including
  creation, credential rotation and revocation.
- [ ] Define permissions, accessible events and rate limits for bot actions.
- [ ] Provide clear bot identification and auditability, then add message,
  thread and other API capabilities as authorized by those permissions.
- [ ] Test access boundaries, credential handling and abuse cases.

Incoming and outgoing webhooks already exist; they do not provide the complete
bot-account capabilities above. Bot accounts are in the PRD's Phase 3 scope,
and their placement after the Phase 2 queue can be changed by the user.
