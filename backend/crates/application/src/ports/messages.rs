//! Messages, search, threads, drafts and shared files.

mod annotations;
mod cursors;
mod drafts;
mod forum;
mod history;
mod threads;
mod writing;

pub use annotations::MessageAnnotations;
pub use cursors::MessageCursors;
pub use drafts::MessageDrafts;
pub use forum::{ForumCursor, ForumOrder, ForumPage, ForumPost, MessageForum};
pub use history::MessageHistory;
pub use threads::MessageThreads;
pub use writing::MessageWriting;

use rustchat_domain::{
    attachment::Attachment,
    conversation::ConversationKind,
    identity::{AttachmentId, ConversationId, MessageId, UserId},
    message::{Message, MessageContent, MessagePage},
};
use time::OffsetDateTime;

/// Longest search text accepted, in characters.
pub const MAX_SEARCH_TEXT_CHARS: usize = 100;

/// Shortest search text accepted, in characters (after trimming).
pub const MIN_SEARCH_TEXT_CHARS: usize = 2;

/// Keyset position in search results, newest first. Carries the sort key itself,
/// so messages sent while a client pages cannot shift the boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageSearchCursor {
    pub created_at: OffsetDateTime,
    pub message: MessageId,
}

impl MessageSearchCursor {
    /// `<created_at unix microseconds>_<message id>`.
    pub fn encode(&self) -> String {
        format!(
            "{}_{}",
            self.created_at.unix_timestamp_nanos() / 1_000,
            self.message.as_uuid()
        )
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (micros, id) = raw.split_once('_')?;
        let micros: i128 = micros.parse().ok()?;
        Some(Self {
            created_at: OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?)
                .ok()?,
            message: MessageId::from_uuid(uuid::Uuid::parse_str(id).ok()?),
        })
    }
}

#[derive(Debug, Clone)]
pub struct MessageSearchQuery {
    /// Trimmed text to find, matched case-insensitively anywhere in a message.
    pub text: String,
    pub conversation: Option<ConversationId>,
    pub thread_filter: Option<bool>,
    pub thread_root: Option<MessageId>,
    /// Only messages from this username (case-insensitive).
    pub sender_username: Option<String>,
    pub since: Option<OffsetDateTime>,
    pub until: Option<OffsetDateTime>,
    pub before: Option<MessageSearchCursor>,
    pub limit: usize,
}

#[derive(Debug, Clone)]
pub struct SearchChannelInfo {
    pub channel_id: uuid::Uuid,
    pub channel_name: String,
    pub community_id: uuid::Uuid,
    pub community_name: String,
}

#[derive(Debug, Clone)]
pub struct MessageSearchHit {
    pub message_id: MessageId,
    pub conversation_id: ConversationId,
    pub conversation_kind: ConversationKind,
    /// Group name, when the conversation is a named group.
    pub conversation_name: Option<String>,
    /// Set when the message was sent in a community channel.
    pub channel: Option<SearchChannelInfo>,
    pub sequence: i64,
    /// The root of the thread this message replies in, so a client can open it.
    pub thread_root_id: Option<MessageId>,
    /// `None` for a webhook post, whose name is then `sender_username`.
    pub sender_id: Option<UserId>,
    pub sender_username: String,
    pub created_at: OffsetDateTime,
    pub edited_at: Option<OffsetDateTime>,
    /// The message text around the first match, whitespace-collapsed.
    pub snippet: String,
}

#[derive(Debug, Clone)]
pub struct MessageSearchPage {
    pub hits: Vec<MessageSearchHit>,
    pub next_cursor: Option<MessageSearchCursor>,
}

#[derive(Debug, Clone, Copy)]
pub struct ThreadInboxCursor {
    pub unread: bool,
    pub activity: OffsetDateTime,
    pub root: MessageId,
}

impl ThreadInboxCursor {
    pub fn encode(self) -> String {
        format!(
            "{}_{}_{}",
            u8::from(self.unread),
            self.activity.unix_timestamp_nanos() / 1_000,
            self.root.as_uuid()
        )
    }
    pub fn decode(raw: &str) -> Option<Self> {
        let mut parts = raw.split('_');
        let unread = match parts.next()? {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        let micros: i128 = parts.next()?.parse().ok()?;
        let root = MessageId::from_uuid(uuid::Uuid::parse_str(parts.next()?).ok()?);
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            unread,
            activity: OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?).ok()?,
            root,
        })
    }
}

#[derive(Debug)]
pub struct ThreadInboxItem {
    pub root: MessageId,
    pub conversation: ConversationId,
    pub community_id: Option<uuid::Uuid>,
    pub conversation_name: String,
    pub preview: String,
    pub activity: OffsetDateTime,
    pub unread_count: i64,
}

pub struct ThreadInboxPage {
    pub items: Vec<ThreadInboxItem>,
    pub next_cursor: Option<ThreadInboxCursor>,
}

pub struct ThreadMessageRequest {
    pub caller: UserId,
    pub conversation: ConversationId,
    pub client_message_id: MessageId,
    pub reply_to_message_id: Option<MessageId>,
    pub thread_root_id: Option<MessageId>,
    pub also_in_channel: bool,
    /// Set only for a new post in a forum channel.
    pub post_title: Option<String>,
    pub content: MessageContent,
    pub attachments: Vec<AttachmentId>,
    pub draft_clear: Option<DraftClear>,
}

#[derive(Debug, Clone)]
pub struct DraftClear {
    pub revision: i64,
    pub content: String,
}

pub struct ThreadPage {
    pub following: bool,
    pub root: Message,
    pub replies: MessagePage,
    pub read_sequence: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct MessageDraft {
    pub content: String,
    pub revision: i64,
    pub reply_to_message_id: Option<MessageId>,
    pub reply_to_preview: Option<String>,
    pub operation_id: uuid::Uuid,
}

pub struct SharedFile {
    pub attachment: Attachment,
    pub message_sequence: i64,
    pub thread_root_id: Option<MessageId>,
}

pub struct SharedFilesPage {
    pub files: Vec<SharedFile>,
    pub next_before: Option<(i64, uuid::Uuid)>,
    pub used_bytes: i64,
}

/// Everything the message use cases need from storage. Each area is its own trait;
/// any type implementing all of them is a `MessageRepository`.
pub trait MessageRepository:
    MessageWriting
    + MessageHistory
    + MessageDrafts
    + MessageThreads
    + MessageAnnotations
    + MessageCursors
    + MessageForum
{
}

impl<T> MessageRepository for T where
    T: MessageWriting
        + MessageHistory
        + MessageDrafts
        + MessageThreads
        + MessageAnnotations
        + MessageCursors
        + MessageForum
{
}
