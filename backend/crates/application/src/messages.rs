//! Message send and history use cases.

mod forum;

pub use forum::{MAX_POST_TITLE_CHARS, post_title};

use std::sync::Arc;

use rustchat_domain::{
    identity::{ConversationId, MessageId, UserId},
    message::{
        DeliveryCursor, Message, MessageContent, MessagePage, MessageReaction, ReactionEmoji,
        ReactionMutation, ReadCursor,
    },
};

use crate::{
    error::AppError,
    ports::{
        MAX_SEARCH_TEXT_CHARS, MIN_SEARCH_TEXT_CHARS, MessageRepository, MessageSearchPage,
        MessageSearchQuery,
    },
};

/// Most results returned in one search page.
const MAX_SEARCH_PAGE: usize = 50;
const MAX_SEARCH_SENDER_CHARS: usize = 64;

#[derive(Debug, Clone, Copy)]
pub struct MessageConfig {
    pub max_page_size: usize,
}

pub struct MessageService {
    messages: Arc<dyn MessageRepository>,
    config: MessageConfig,
}

impl MessageService {
    pub async fn shared_files(
        &self,
        caller: UserId,
        conversation: ConversationId,
        category: &str,
        before: Option<(i64, uuid::Uuid)>,
        limit: usize,
    ) -> Result<crate::ports::SharedFilesPage, AppError> {
        self.messages
            .shared_files(caller, conversation, category, before, limit.clamp(1, 100))
            .await
    }
    pub async fn get_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
    ) -> Result<Option<crate::ports::MessageDraft>, AppError> {
        self.messages.get_draft(caller, conversation, root).await
    }

    #[allow(clippy::too_many_arguments)] // One revision-checked write, including its quote target.
    pub async fn save_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
        content: String,
        reply_to_message_id: Option<MessageId>,
        revision: i64,
        operation: uuid::Uuid,
    ) -> Result<crate::ports::MessageDraft, AppError> {
        if revision < 0
            || content.chars().count() > 4000
            || content.len() > 16000
            || content.contains('\0')
        {
            return Err(AppError::InvalidDraft);
        }
        self.messages
            .save_draft(
                caller,
                conversation,
                root,
                content,
                reply_to_message_id,
                revision,
                operation,
            )
            .await
    }
    pub async fn pinned_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<Message>, AppError> {
        self.messages.pinned_messages(caller, conversation).await
    }

    pub async fn set_message_pinned(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        pinned: bool,
    ) -> Result<bool, AppError> {
        self.messages
            .set_message_pinned(caller, conversation, message, pinned)
            .await
    }
    pub async fn thread_inbox(
        &self,
        caller: UserId,
        before: Option<crate::ports::ThreadInboxCursor>,
        limit: usize,
    ) -> Result<crate::ports::ThreadInboxPage, AppError> {
        self.messages
            .thread_inbox(caller, before, limit.clamp(1, 50))
            .await
    }
    pub async fn thread_notification_recipients(
        &self,
        message: MessageId,
    ) -> Result<Vec<UserId>, AppError> {
        self.messages.thread_notification_recipients(message).await
    }
    pub async fn thread_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        before: Option<i64>,
        limit: usize,
    ) -> Result<crate::ports::ThreadPage, AppError> {
        self.messages
            .thread_for_member(
                caller,
                conversation,
                root,
                before,
                limit.clamp(1, self.config.max_page_size),
            )
            .await
    }
    pub async fn set_thread_following(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        following: bool,
    ) -> Result<(), AppError> {
        self.messages
            .set_thread_following(caller, conversation, root, following)
            .await
    }
    pub async fn mark_thread_read(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        sequence: i64,
    ) -> Result<i64, AppError> {
        if sequence < 0 {
            return Err(AppError::InvalidReadCursor);
        }
        self.messages
            .mark_thread_read(caller, conversation, root, sequence)
            .await
    }
    pub async fn thread_unread_counts(
        &self,
        caller: UserId,
        conversation: ConversationId,
        roots: &[MessageId],
    ) -> Result<Vec<(MessageId, i64)>, AppError> {
        if roots.is_empty() {
            return Ok(Vec::new());
        }
        self.messages
            .thread_unread_counts(caller, conversation, roots)
            .await
    }
    pub async fn send_thread_message(
        &self,
        mut request: crate::ports::ThreadMessageRequest,
    ) -> Result<Message, AppError> {
        if request.attachments.len() > 10 {
            return Err(AppError::InvalidAttachmentRequest);
        }
        request.content = MessageContent::parse_with_attachments(
            request.content.as_str().to_owned(),
            !request.attachments.is_empty(),
        )?;
        self.messages.send_thread_message(request).await
    }
    pub fn new(messages: Arc<dyn MessageRepository>, config: MessageConfig) -> Self {
        Self { messages, config }
    }

    pub async fn send(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: String,
    ) -> Result<Message, AppError> {
        let content = MessageContent::parse(content)?;
        self.messages
            .send(
                caller,
                conversation,
                client_message_id,
                reply_to_message_id,
                content,
            )
            .await
    }

    pub async fn send_with_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: String,
        attachments: Vec<rustchat_domain::identity::AttachmentId>,
    ) -> Result<Message, AppError> {
        if attachments.len() > 10 {
            return Err(AppError::InvalidAttachmentRequest);
        }
        let content = MessageContent::parse_with_attachments(content, !attachments.is_empty())?;
        self.messages
            .send_with_attachments(
                caller,
                conversation,
                client_message_id,
                reply_to_message_id,
                content,
                attachments,
            )
            .await
    }

    /// Searches the messages `caller` may read. The text is trimmed and must be
    /// 2 to 100 characters; the repository enforces access, so a conversation
    /// filter for somewhere the caller cannot read simply finds nothing.
    pub async fn search(
        &self,
        caller: UserId,
        mut query: MessageSearchQuery,
    ) -> Result<MessageSearchPage, AppError> {
        query.text = query.text.trim().to_owned();
        let length = query.text.chars().count();
        if !(MIN_SEARCH_TEXT_CHARS..=MAX_SEARCH_TEXT_CHARS).contains(&length) {
            return Err(AppError::InvalidSearch);
        }
        query.sender_username = match query.sender_username.take() {
            None => None,
            Some(name) => {
                let name = name.trim().to_owned();
                if name.is_empty() || name.chars().count() > MAX_SEARCH_SENDER_CHARS {
                    return Err(AppError::InvalidSearch);
                }
                Some(name)
            }
        };
        if query
            .since
            .zip(query.until)
            .is_some_and(|(since, until)| since > until)
        {
            return Err(AppError::InvalidSearch);
        }
        query.limit = query
            .limit
            .clamp(1, self.config.max_page_size.min(MAX_SEARCH_PAGE));
        self.messages.search(caller, query).await
    }

    pub async fn list(
        &self,
        caller: UserId,
        conversation: ConversationId,
        before_sequence: Option<i64>,
        after_sequence: Option<i64>,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        self.messages
            .list_for_member(
                caller,
                conversation,
                before_sequence,
                after_sequence,
                limit.clamp(1, self.config.max_page_size),
            )
            .await
    }

    pub async fn edit(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        content: String,
    ) -> Result<Message, AppError> {
        self.messages
            .edit(
                caller,
                conversation,
                message,
                MessageContent::parse(content)?,
            )
            .await
    }

    pub async fn delete(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
    ) -> Result<Message, AppError> {
        self.messages.delete(caller, conversation, message).await
    }

    pub async fn advance_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
    ) -> Result<ReadCursor, AppError> {
        if sequence < 0 {
            return Err(AppError::InvalidReadCursor);
        }
        self.messages
            .advance_read_cursor(
                caller,
                conversation,
                sequence,
                time::OffsetDateTime::now_utc(),
            )
            .await
    }

    /// Marks messages after `sequence` as unread again for the caller.
    pub async fn rewind_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
    ) -> Result<ReadCursor, AppError> {
        if sequence < 0 {
            return Err(AppError::InvalidReadCursor);
        }
        self.messages
            .rewind_read_cursor(
                caller,
                conversation,
                sequence,
                time::OffsetDateTime::now_utc(),
            )
            .await
    }

    pub async fn read_cursors(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<ReadCursor>, AppError> {
        self.messages
            .read_cursors_for_member(caller, conversation)
            .await
    }

    pub async fn list_reactions(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<MessageReaction>, AppError> {
        if messages.len() > 100 {
            return Err(AppError::InvalidReactionRequest);
        }
        self.messages
            .list_reactions(caller, conversation, messages)
            .await
    }

    pub async fn set_reaction(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        emoji: String,
        added: bool,
    ) -> Result<ReactionMutation, AppError> {
        let emoji = ReactionEmoji::parse(emoji)?;
        self.messages
            .set_reaction(
                caller,
                conversation,
                message,
                emoji,
                added,
                time::OffsetDateTime::now_utc(),
            )
            .await
    }

    pub async fn advance_delivery_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
    ) -> Result<DeliveryCursor, AppError> {
        if sequence < 0 {
            return Err(AppError::InvalidDeliveryCursor);
        }
        self.messages
            .advance_delivery_cursor(
                caller,
                conversation,
                sequence,
                time::OffsetDateTime::now_utc(),
            )
            .await
    }

    pub async fn delivery_cursors(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<DeliveryCursor>, AppError> {
        self.messages
            .delivery_cursors_for_member(caller, conversation)
            .await
    }
}
