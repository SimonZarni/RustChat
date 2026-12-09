//! Messages, search, threads, drafts and shared files.

use async_trait::async_trait;
use rustchat_domain::{
    attachment::Attachment,
    conversation::ConversationKind,
    identity::{AttachmentId, ConversationId, MessageId, UserId},
    message::{
        DeliveryCursor, Message, MessageContent, MessagePage, MessageReaction, ReactionEmoji,
        ReactionMutation, ReadCursor,
    },
};
use time::OffsetDateTime;

use crate::error::AppError;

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

#[async_trait]
pub trait MessageRepository: Send + Sync {
    async fn shared_files(
        &self,
        caller: UserId,
        conversation: ConversationId,
        category: &str,
        before: Option<(i64, uuid::Uuid)>,
        limit: usize,
    ) -> Result<SharedFilesPage, AppError>;
    async fn get_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
    ) -> Result<Option<MessageDraft>, AppError>;
    #[allow(clippy::too_many_arguments)] // One revision-checked write, including its quote target.
    async fn save_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
        content: String,
        reply_to_message_id: Option<MessageId>,
        revision: i64,
        operation: uuid::Uuid,
    ) -> Result<MessageDraft, AppError>;
    async fn pinned_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<Message>, AppError>;
    async fn set_message_pinned(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        pinned: bool,
    ) -> Result<bool, AppError>;
    async fn thread_inbox(
        &self,
        caller: UserId,
        before: Option<ThreadInboxCursor>,
        limit: usize,
    ) -> Result<ThreadInboxPage, AppError>;
    async fn thread_notification_recipients(
        &self,
        message: MessageId,
    ) -> Result<Vec<UserId>, AppError>;
    async fn thread_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        before_sequence: Option<i64>,
        limit: usize,
    ) -> Result<ThreadPage, AppError>;
    async fn set_thread_following(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        following: bool,
    ) -> Result<(), AppError>;
    async fn mark_thread_read(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        sequence: i64,
    ) -> Result<i64, AppError>;
    /// Replies the caller has not read in each thread they follow, among the
    /// given roots. Threads the caller does not follow are omitted.
    async fn thread_unread_counts(
        &self,
        caller: UserId,
        conversation: ConversationId,
        roots: &[MessageId],
    ) -> Result<Vec<(MessageId, i64)>, AppError>;
    async fn send_thread_message(&self, request: ThreadMessageRequest)
    -> Result<Message, AppError>;
    /// Messages the caller may read that contain the query text, newest first.
    async fn search(
        &self,
        caller: UserId,
        query: MessageSearchQuery,
    ) -> Result<MessageSearchPage, AppError>;
    async fn send(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: MessageContent,
    ) -> Result<Message, AppError>;
    async fn send_with_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: MessageContent,
        attachments: Vec<AttachmentId>,
    ) -> Result<Message, AppError> {
        if !attachments.is_empty() {
            return Err(AppError::InvalidAttachmentRequest);
        }
        self.send(
            caller,
            conversation,
            client_message_id,
            reply_to_message_id,
            content,
        )
        .await
    }
    async fn edit(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        content: MessageContent,
    ) -> Result<Message, AppError>;
    async fn delete(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
    ) -> Result<Message, AppError>;
    async fn list_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        before_sequence: Option<i64>,
        after_sequence: Option<i64>,
        limit: usize,
    ) -> Result<MessagePage, AppError>;
    async fn advance_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<ReadCursor, AppError>;
    /// Moves the caller's read position back to `sequence` ("mark as unread"). It
    /// never moves the position forward; a value at or above the current one
    /// leaves it unchanged.
    async fn rewind_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<ReadCursor, AppError>;
    async fn read_cursors_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<ReadCursor>, AppError>;
    async fn list_reactions(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<MessageReaction>, AppError>;
    async fn set_reaction(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        emoji: ReactionEmoji,
        added: bool,
        now: OffsetDateTime,
    ) -> Result<ReactionMutation, AppError>;
    async fn advance_delivery_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<DeliveryCursor, AppError>;
    async fn delivery_cursors_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<DeliveryCursor>, AppError>;
}
