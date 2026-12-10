# 0023. Split the message repository port by area

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

`MessageRepository` declared 25 methods, and its PostgreSQL implementation was about 1,500 lines, mostly one `impl` block that Rust requires to stay in one file. As with [0022](0022-split-the-community-repository-port.md), the port has one consumer (`MessageService`) and one implementation.

## Decision

Apply the pattern of 0022. `MessageRepository` combines six traits, with a blanket implementation, and `PgMessageRepository` implements each in its own file:

| Trait | Covers |
|---|---|
| `MessageWriting` | Sending (including thread replies and attachments), editing, deleting |
| `MessageHistory` | Conversation history, search, shared files |
| `MessageDrafts` | Synchronized drafts |
| `MessageThreads` | Thread inbox, following, thread read state |
| `MessageAnnotations` | Reactions and pins |
| `MessageCursors` | Read and delivery cursors |

The three send methods stay in one trait because they call each other. Guards and row mappers shared between areas stay in `postgres/messages.rs`. Method bodies, SQL and transaction boundaries do not change.

## Alternatives considered

The same as in 0022.

## Consequences

The same as in 0022. `MessageService`, bootstrap and the test harnesses are unchanged. `writing.rs` remains the largest file, mainly because of `send_thread_message`; shortening that function would be a behaviour-sensitive change and is not part of this decision.
