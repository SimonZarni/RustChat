use super::*;
use async_trait::async_trait;
use rustchat_domain::{
    conversation::ConversationKind,
    identity::{ProfilePrivacy, User, Username},
};
use std::sync::Mutex;
use time::OffsetDateTime;

#[derive(Default)]
struct Users(Vec<User>);

#[async_trait]
impl crate::ports::UserRepository for Users {
    async fn create(
        &self,
        _: crate::ports::NewUser,
    ) -> Result<crate::ports::CreateUserOutcome, AppError> {
        Ok(crate::ports::CreateUserOutcome::Created)
    }
    async fn find_credentials(
        &self,
        _: &Username,
    ) -> Result<Option<crate::ports::UserCredentials>, AppError> {
        Ok(None)
    }
    async fn find_discoverable(
        &self,
        _caller: UserId,
        username: &Username,
    ) -> Result<Option<User>, AppError> {
        Ok(self
            .0
            .iter()
            .find(|user| &user.username == username)
            .cloned())
    }
    async fn find_profile_for_caller(
        &self,
        _caller: UserId,
        _: &Username,
    ) -> Result<Option<rustchat_domain::identity::UserProfile>, AppError> {
        Ok(None)
    }
    async fn get_privacy(&self, _: UserId) -> Result<ProfilePrivacy, AppError> {
        Ok(ProfilePrivacy::default())
    }
    async fn update_privacy(
        &self,
        _: UserId,
        privacy: ProfilePrivacy,
    ) -> Result<ProfilePrivacy, AppError> {
        Ok(privacy)
    }
    async fn deactivate_account(&self, _: UserId, _: OffsetDateTime) -> Result<(), AppError> {
        Ok(())
    }
    async fn delete_account(
        &self,
        _: UserId,
        _: &Username,
        _: &str,
        _: OffsetDateTime,
    ) -> Result<(), AppError> {
        Ok(())
    }
    async fn list_admin_audit(
        &self,
        _: Option<rustchat_domain::identity::AuditEventId>,
        _: usize,
    ) -> Result<crate::ports::AuditPage, AppError> {
        unreachable!("not used by conversation tests")
    }
    async fn email_status(&self, _: UserId) -> Result<crate::ports::EmailStatus, AppError> {
        unreachable!("not used by conversation tests")
    }
    async fn set_email(
        &self,
        _: UserId,
        _: Option<&rustchat_domain::identity::EmailAddress>,
    ) -> Result<(), AppError> {
        unreachable!("not used by conversation tests")
    }
    async fn issue_email_verification_token(
        &self,
        _: UserId,
        _: &rustchat_domain::identity::EmailAddress,
        _: crate::ports::TokenDigest,
        _: OffsetDateTime,
        _: OffsetDateTime,
    ) -> Result<bool, AppError> {
        unreachable!("not used by conversation tests")
    }
    async fn verify_email_with_token(
        &self,
        _: crate::ports::TokenDigest,
        _: OffsetDateTime,
    ) -> Result<crate::ports::VerifyEmailOutcome, AppError> {
        unreachable!("not used by conversation tests")
    }
    async fn issue_password_reset_token(
        &self,
        _: &rustchat_domain::identity::EmailAddress,
        _: crate::ports::TokenDigest,
        _: OffsetDateTime,
        _: OffsetDateTime,
    ) -> Result<bool, AppError> {
        Ok(false)
    }
    async fn reset_password_with_token(
        &self,
        _: crate::ports::TokenDigest,
        _: String,
        _: OffsetDateTime,
    ) -> Result<bool, AppError> {
        Ok(false)
    }
    async fn list_admin_users(&self, _: i64) -> Result<Vec<crate::ports::AdminUser>, AppError> {
        Ok(Vec::new())
    }
    async fn set_user_suspended(
        &self,
        _: UserId,
        _: UserId,
        _: bool,
        _: OffsetDateTime,
    ) -> Result<crate::ports::AdminUser, AppError> {
        Err(AppError::NotFound)
    }
    async fn update_username(
        &self,
        user_id: UserId,
        username: &Username,
    ) -> Result<User, AppError> {
        self.0
            .iter()
            .find(|user| user.id == user_id)
            .map(|user| User {
                username: username.clone(),
                ..user.clone()
            })
            .ok_or(AppError::NotFound)
    }
    async fn get_profile(
        &self,
        user_id: UserId,
    ) -> Result<rustchat_domain::identity::UserProfile, AppError> {
        let user = self
            .0
            .iter()
            .find(|user| user.id == user_id)
            .ok_or(AppError::NotFound)?;
        Ok(rustchat_domain::identity::UserProfile {
            user_id,
            username: user.username.clone(),
            display_name: user.username.to_string(),
            bio: String::new(),
            updated_at: user.created_at,
        })
    }
    async fn update_profile(
        &self,
        user_id: UserId,
        display_name: &str,
        bio: &str,
        now: OffsetDateTime,
    ) -> Result<rustchat_domain::identity::UserProfile, AppError> {
        let user = self
            .0
            .iter()
            .find(|user| user.id == user_id)
            .ok_or(AppError::NotFound)?;
        Ok(rustchat_domain::identity::UserProfile {
            user_id,
            username: user.username.clone(),
            display_name: display_name.to_owned(),
            bio: bio.to_owned(),
            updated_at: now,
        })
    }
}

#[derive(Default)]
struct Conversations(Mutex<Vec<(UserId, UserId)>>);

#[async_trait]
impl ConversationRepository for Conversations {
    async fn private_activity_members(
        &self,
        _: UserId,
        _: ConversationId,
        _: bool,
    ) -> Result<Vec<UserId>, AppError> {
        Ok(Vec::new())
    }
    async fn create_or_get_direct(
        &self,
        caller: UserId,
        target: UserId,
    ) -> Result<Conversation, AppError> {
        self.0.lock().unwrap().push((caller, target));
        Ok(Conversation {
            id: ConversationId::new(),
            kind: ConversationKind::Direct,
            name: None,
            created_by: caller,
            created_at: OffsetDateTime::UNIX_EPOCH,
            members: vec![caller, target],
        })
    }
    async fn create_group(
        &self,
        _: UserId,
        _: Option<ConversationName>,
        _: Vec<UserId>,
        _: usize,
    ) -> Result<Conversation, AppError> {
        Err(AppError::NotFound)
    }
    async fn add_member(
        &self,
        _: UserId,
        _: ConversationId,
        _: UserId,
        _: usize,
    ) -> Result<(), AppError> {
        Err(AppError::NotFound)
    }
    async fn remove_member(&self, _: UserId, _: ConversationId, _: UserId) -> Result<(), AppError> {
        Err(AppError::NotFound)
    }
    async fn list_for_member(
        &self,
        _: UserId,
        _: Option<crate::ports::ConversationCursor>,
        _: usize,
    ) -> Result<crate::ports::ConversationSummaryPage, AppError> {
        Err(AppError::NotFound)
    }
    async fn find_for_member(
        &self,
        _: UserId,
        _: ConversationId,
    ) -> Result<Conversation, AppError> {
        Err(AppError::NotFound)
    }
    async fn members_for_member(
        &self,
        _: UserId,
        _: ConversationId,
    ) -> Result<Vec<User>, AppError> {
        Err(AppError::NotFound)
    }
    async fn members_presence_for_member(
        &self,
        _: UserId,
        _: ConversationId,
    ) -> Result<Vec<(User, bool)>, AppError> {
        Err(AppError::NotFound)
    }
    async fn share_conversation(&self, _: UserId, _: UserId) -> Result<bool, AppError> {
        Ok(false)
    }
}

fn user(name: &str) -> User {
    User {
        id: UserId::new(),
        username: Username::parse(name).unwrap(),
        created_at: OffsetDateTime::UNIX_EPOCH,
    }
}

#[tokio::test]
async fn direct_creation_normalizes_username_and_rejects_self_conversations() {
    let alice = user("alice");
    let bobby = user("bobby");
    let users = Arc::new(Users(vec![alice.clone(), bobby.clone()]));
    let conversations = Arc::new(Conversations::default());
    let service = ConversationService::new(
        users,
        conversations.clone(),
        ConversationConfig {
            max_members: 100,
            max_page_size: 100,
        },
    );

    let created = service.create_direct(alice.id, "BOBBY").await.unwrap();
    assert_eq!(created.members, vec![alice.id, bobby.id]);
    assert_eq!(
        conversations.0.lock().unwrap().as_slice(),
        &[(alice.id, bobby.id)]
    );
    assert!(matches!(
        service.create_direct(alice.id, "Alice").await,
        Err(AppError::InvalidConversationRequest)
    ));
    assert_eq!(conversations.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn group_creation_enforces_cap_including_creator() {
    let service = ConversationService::new(
        Arc::new(Users::default()),
        Arc::new(Conversations::default()),
        ConversationConfig {
            max_members: 2,
            max_page_size: 100,
        },
    );
    let caller = UserId::new();
    let too_many = service
        .create_group(caller, None, &["bobby".into(), "carol".into()])
        .await;
    assert!(matches!(too_many, Err(AppError::ConversationMemberLimit)));
}

#[tokio::test]
async fn group_names_are_validated_before_any_lookup() {
    let service = ConversationService::new(
        Arc::new(Users::default()),
        Arc::new(Conversations::default()),
        ConversationConfig {
            max_members: 10,
            max_page_size: 100,
        },
    );
    let caller = UserId::new();
    let members = ["bobby".to_string()];
    for invalid in [
        "",
        "   ",
        "line
break",
        &"x".repeat(81),
    ] {
        let result = service.create_group(caller, Some(invalid), &members).await;
        assert!(
            matches!(result, Err(AppError::InvalidConversationName(_))),
            "{invalid:?} should be rejected"
        );
    }
    // A valid name passes validation and reaches the member lookup instead.
    let result = service
        .create_group(caller, Some("  Weekend  "), &members)
        .await;
    assert!(matches!(result, Err(AppError::NotFound)));
}
