//! Forum posts: creating, listing and closing them.

use rustchat_domain::identity::{ChannelId, ConversationId, MessageId, UserId};

use crate::{
    error::AppError,
    ports::{ForumCursor, ForumOrder, ForumPage, ForumPost},
};

use super::MessageService;

/// Longest post title, in characters.
pub const MAX_POST_TITLE_CHARS: usize = 120;
const MAX_POST_PAGE: usize = 50;

/// A title with the surrounding space removed, on one line.
pub fn post_title(raw: &str) -> Result<String, AppError> {
    let title = raw.trim();
    let length = title.chars().count();
    if length == 0 || length > MAX_POST_TITLE_CHARS || title.chars().any(char::is_control) {
        return Err(AppError::InvalidPost);
    }
    Ok(title.to_owned())
}

impl MessageService {
    pub async fn forum_conversation(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<ConversationId, AppError> {
        self.messages.forum_conversation(caller, channel).await
    }

    pub async fn forum_posts(
        &self,
        caller: UserId,
        channel: ChannelId,
        order: ForumOrder,
        before: Option<ForumCursor>,
        limit: usize,
    ) -> Result<ForumPage, AppError> {
        let limit = limit.clamp(1, MAX_POST_PAGE);
        self.messages
            .forum_posts(caller, channel, order, before, limit)
            .await
    }

    pub async fn forum_post(
        &self,
        caller: UserId,
        channel: ChannelId,
        post: MessageId,
    ) -> Result<ForumPost, AppError> {
        self.messages.forum_post(caller, channel, post).await
    }

    pub async fn set_post_closed(
        &self,
        caller: UserId,
        channel: ChannelId,
        post: MessageId,
        closed: bool,
    ) -> Result<(), AppError> {
        self.messages
            .set_post_closed(caller, channel, post, closed)
            .await
    }
}

#[cfg(test)]
mod tests;
