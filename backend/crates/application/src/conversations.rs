//! Conversation creation, listing and membership use cases.

use std::sync::Arc;

use rustchat_domain::{
    conversation::{Conversation, ConversationName},
    identity::{ConversationId, UserId, Username},
};

use crate::{
    error::AppError,
    ports::{ConversationRepository, UserRepository},
};

#[derive(Debug, Clone, Copy)]
pub struct ConversationConfig {
    pub max_members: usize,
    pub max_page_size: usize,
}

pub struct ConversationService {
    users: Arc<dyn UserRepository>,
    conversations: Arc<dyn ConversationRepository>,
    config: ConversationConfig,
}

impl ConversationService {
    pub async fn private_activity_members(
        &self,
        caller: UserId,
        conversation: ConversationId,
        group_only: bool,
    ) -> Result<Vec<UserId>, AppError> {
        self.conversations
            .private_activity_members(caller, conversation, group_only)
            .await
    }
    pub fn new(
        users: Arc<dyn UserRepository>,
        conversations: Arc<dyn ConversationRepository>,
        config: ConversationConfig,
    ) -> Self {
        Self {
            users,
            conversations,
            config,
        }
    }

    pub async fn create_direct(
        &self,
        caller: UserId,
        username: &str,
    ) -> Result<Conversation, AppError> {
        let username = Username::parse(username)?;
        let target = self
            .users
            .find_discoverable(caller, &username)
            .await?
            .ok_or(AppError::NotFound)?;
        if caller == target.id {
            return Err(AppError::InvalidConversationRequest);
        }
        self.conversations
            .create_or_get_direct(caller, target.id)
            .await
    }

    pub async fn create_group(
        &self,
        caller: UserId,
        name: Option<&str>,
        usernames: &[String],
    ) -> Result<Conversation, AppError> {
        let name = name.map(ConversationName::parse).transpose()?;
        if usernames.is_empty() || usernames.len().saturating_add(1) > self.config.max_members {
            return Err(AppError::ConversationMemberLimit);
        }
        let mut members = vec![caller];
        for raw in usernames {
            let username = Username::parse(raw)?;
            let user = self
                .users
                .find_discoverable(caller, &username)
                .await?
                .ok_or(AppError::NotFound)?;
            if members.contains(&user.id) {
                return Err(AppError::InvalidConversationRequest);
            }
            members.push(user.id);
        }
        self.conversations
            .create_group(caller, name, members, self.config.max_members)
            .await
    }

    pub async fn add_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        username: &str,
    ) -> Result<(), AppError> {
        let username = Username::parse(username)?;
        let user = self
            .users
            .find_discoverable(caller, &username)
            .await?
            .ok_or(AppError::NotFound)?;
        self.conversations
            .add_member(caller, conversation, user.id, self.config.max_members)
            .await
    }

    pub async fn remove_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        member: UserId,
    ) -> Result<(), AppError> {
        self.conversations
            .remove_member(caller, conversation, member)
            .await
    }

    pub async fn list(
        &self,
        caller: UserId,
        before: Option<crate::ports::ConversationCursor>,
        limit: usize,
    ) -> Result<crate::ports::ConversationSummaryPage, AppError> {
        self.conversations
            .list_for_member(caller, before, limit.clamp(1, self.config.max_page_size))
            .await
    }

    pub async fn get(&self, caller: UserId, id: ConversationId) -> Result<Conversation, AppError> {
        self.conversations.find_for_member(caller, id).await
    }

    pub async fn members(
        &self,
        caller: UserId,
        id: ConversationId,
    ) -> Result<Vec<rustchat_domain::identity::User>, AppError> {
        self.conversations.members_for_member(caller, id).await
    }

    pub async fn members_presence(
        &self,
        caller: UserId,
        id: ConversationId,
    ) -> Result<Vec<(rustchat_domain::identity::User, bool)>, AppError> {
        self.conversations
            .members_presence_for_member(caller, id)
            .await
    }

    pub async fn share_conversation(
        &self,
        first: UserId,
        second: UserId,
    ) -> Result<bool, AppError> {
        self.conversations.share_conversation(first, second).await
    }
}

#[cfg(test)]
mod tests;
