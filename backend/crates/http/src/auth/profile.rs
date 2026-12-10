//! Profiles, usernames and privacy.

use super::*;

#[derive(Serialize)]
pub struct ProfileDto {
    pub(super) id: Uuid,
    pub(super) username: String,
    pub(super) display_name: String,
    pub(super) bio: String,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) updated_at: OffsetDateTime,
}

impl From<UserProfile> for ProfileDto {
    fn from(profile: UserProfile) -> Self {
        Self {
            id: profile.user_id.as_uuid(),
            username: profile.username.to_string(),
            display_name: profile.display_name,
            bio: profile.bio,
            updated_at: profile.updated_at,
        }
    }
}

#[derive(Serialize)]
pub struct ProfileEnvelope {
    pub(super) profile: ProfileDto,
}

#[derive(Serialize)]
pub struct PrivacyDto {
    pub(super) discoverable: bool,
    pub(super) profile_visibility: &'static str,
    pub(super) presence_visible: bool,
}

impl From<ProfilePrivacy> for PrivacyDto {
    fn from(value: ProfilePrivacy) -> Self {
        Self {
            discoverable: value.discoverable,
            profile_visibility: match value.visibility {
                ProfileVisibility::Everyone => "everyone",
                ProfileVisibility::ConversationMembers => "conversation_members",
            },
            presence_visible: value.presence_visible,
        }
    }
}

#[derive(Serialize)]
pub struct PrivacyEnvelope {
    pub(super) privacy: PrivacyDto,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdatePrivacy {
    pub(super) discoverable: bool,
    pub(super) profile_visibility: PrivacyChoice,
    #[serde(default = "default_presence_visible")]
    pub(super) presence_visible: bool,
}

pub(super) fn default_presence_visible() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyChoice {
    Everyone,
    ConversationMembers,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateProfile {
    pub(super) display_name: String,
    pub(super) bio: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUsername {
    pub(super) username: String,
}

pub async fn update_username(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ApiJson(body): ApiJson<UpdateUsername>,
) -> Result<Json<UserEnvelope>, ApiError> {
    let user = state
        .auth
        .update_username(auth.user.id, &body.username)
        .await?;
    Ok(Json(UserEnvelope {
        user: UserDto::from(&user),
    }))
}

pub async fn profile(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
) -> Result<Json<ProfileEnvelope>, ApiError> {
    let profile = state.auth.profile(auth.user.id).await?;
    Ok(Json(ProfileEnvelope {
        profile: profile.into(),
    }))
}

pub async fn update_profile(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ApiJson(body): ApiJson<UpdateProfile>,
) -> Result<Json<ProfileEnvelope>, ApiError> {
    let profile = state
        .auth
        .update_profile(auth.user.id, &body.display_name, &body.bio)
        .await?;
    Ok(Json(ProfileEnvelope {
        profile: profile.into(),
    }))
}

pub async fn user_profile(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(username): Path<String>,
) -> Result<Json<ProfileEnvelope>, ApiError> {
    let profile = state.auth.user_profile(auth.user.id, &username).await?;
    Ok(Json(ProfileEnvelope {
        profile: profile.into(),
    }))
}

pub async fn privacy(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
) -> Result<Json<PrivacyEnvelope>, ApiError> {
    let privacy = state.auth.privacy(auth.user.id).await?;
    Ok(Json(PrivacyEnvelope {
        privacy: privacy.into(),
    }))
}

pub async fn update_privacy(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ApiJson(body): ApiJson<UpdatePrivacy>,
) -> Result<Json<PrivacyEnvelope>, ApiError> {
    let privacy = state
        .auth
        .update_privacy(
            auth.user.id,
            ProfilePrivacy {
                discoverable: body.discoverable,
                visibility: body.profile_visibility.into(),
                presence_visible: body.presence_visible,
            },
        )
        .await?;
    let user = auth.user.id.as_uuid();
    let online = if privacy.presence_visible {
        Some(state.presence.online_among(&[user]).await.contains(&user))
    } else {
        None
    };
    state.publish_presence(crate::PresenceEvent {
        user_id: auth.user.id.as_uuid(),
        online,
        occurred_at: OffsetDateTime::now_utc(),
    });
    Ok(Json(PrivacyEnvelope {
        privacy: privacy.into(),
    }))
}
