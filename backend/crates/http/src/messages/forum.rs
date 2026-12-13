//! Posts in forum channels.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rustchat_application::{
    error::AppError,
    messages::post_title,
    ports::{ForumCursor, ForumOrder, ForumPost, ThreadMessageRequest},
};
use rustchat_domain::{
    identity::{ChannelId, MessageId, UserId},
    message::MessageContent,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{MessageDto, publish_sent};

const DEFAULT_PAGE: usize = 20;

#[derive(Serialize)]
pub struct PostDto {
    message: MessageDto,
    title: String,
    closed: bool,
    can_close: bool,
    #[serde(with = "time::serde::rfc3339")]
    last_activity_at: time::OffsetDateTime,
    /// Replies not yet read in a post the caller follows.
    unread_count: i64,
}

impl PostDto {
    fn new(post: ForumPost, unread_count: i64) -> Self {
        Self {
            message: post.message.into(),
            title: post.title,
            closed: post.closed,
            can_close: post.can_close,
            last_activity_at: post.last_activity,
            unread_count,
        }
    }
}

#[derive(Serialize)]
pub struct PostEnvelope {
    post: PostDto,
}

#[derive(Serialize)]
pub struct PostsEnvelope {
    posts: Vec<PostDto>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
pub struct PostsQuery {
    sort: Option<String>,
    before: Option<String>,
    limit: Option<usize>,
}

fn bad_request() -> ApiError {
    ApiError::BadRequest(StatusCode::BAD_REQUEST)
}

fn parse_query(query: &PostsQuery) -> Result<(ForumOrder, Option<ForumCursor>), ApiError> {
    let order = match query.sort.as_deref() {
        None | Some("activity") => ForumOrder::Activity,
        Some("newest") => ForumOrder::Newest,
        Some(_) => return Err(bad_request()),
    };
    let before = match query.before.as_deref() {
        None => None,
        Some(raw) => Some(ForumCursor::decode(raw).ok_or_else(bad_request)?),
    };
    Ok((order, before))
}

/// Attaches each followed post's unread reply count.
async fn with_unread(
    state: &AppState,
    caller: UserId,
    channel: ChannelId,
    posts: Vec<ForumPost>,
) -> Result<Vec<PostDto>, ApiError> {
    let conversation = state.messages.forum_conversation(caller, channel).await?;
    let ids: Vec<MessageId> = posts.iter().map(|post| post.message.id).collect();
    let unread = state
        .messages
        .thread_unread_counts(caller, conversation, &ids)
        .await?;
    Ok(posts
        .into_iter()
        .map(|post| {
            let count = unread.iter().find(|(id, _)| *id == post.message.id);
            let count = count.map_or(0, |(_, count)| *count);
            PostDto::new(post, count)
        })
        .collect())
}

pub async fn forum_posts(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(channel): Path<Uuid>,
    Query(query): Query<PostsQuery>,
) -> Result<Json<PostsEnvelope>, ApiError> {
    let (order, before) = parse_query(&query)?;
    let channel = ChannelId::from_uuid(channel);
    let limit = query.limit.unwrap_or(DEFAULT_PAGE);
    let page = state
        .messages
        .forum_posts(auth.user.id, channel, order, before, limit)
        .await?;
    Ok(Json(PostsEnvelope {
        next_cursor: page.next_cursor.map(ForumCursor::encode),
        posts: with_unread(&state, auth.user.id, channel, page.posts).await?,
    }))
}

pub async fn forum_post(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((channel, post)): Path<(Uuid, Uuid)>,
) -> Result<Json<PostEnvelope>, ApiError> {
    let post = state
        .messages
        .forum_post(
            auth.user.id,
            ChannelId::from_uuid(channel),
            MessageId::from_uuid(post),
        )
        .await?;
    Ok(Json(PostEnvelope {
        post: PostDto::new(post, 0),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatePost {
    client_message_id: Uuid,
    title: String,
    content: String,
}

pub async fn create_post(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(channel): Path<Uuid>,
    ApiJson(body): ApiJson<CreatePost>,
) -> Result<(StatusCode, Json<PostEnvelope>), ApiError> {
    let channel = ChannelId::from_uuid(channel);
    let title = post_title(&body.title)?;
    let content = MessageContent::parse(body.content).map_err(AppError::from)?;
    let conversation = state
        .messages
        .forum_conversation(auth.user.id, channel)
        .await?;
    let message = state
        .messages
        .send_thread_message(ThreadMessageRequest {
            caller: auth.user.id,
            conversation,
            client_message_id: MessageId::from_uuid(body.client_message_id),
            reply_to_message_id: None,
            thread_root_id: None,
            also_in_channel: false,
            post_title: Some(title),
            content,
            attachments: Vec::new(),
            draft_clear: None,
        })
        .await?;
    publish_sent(&state, auth.user.id, conversation, &message).await?;
    let post = state
        .messages
        .forum_post(auth.user.id, channel, message.id)
        .await?;
    let post = PostDto::new(post, 0);
    Ok((StatusCode::CREATED, Json(PostEnvelope { post })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetClosed {
    closed: bool,
}

pub async fn set_post_closed(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((channel, post)): Path<(Uuid, Uuid)>,
    ApiJson(body): ApiJson<SetClosed>,
) -> Result<StatusCode, ApiError> {
    state
        .messages
        .set_post_closed(
            auth.user.id,
            ChannelId::from_uuid(channel),
            MessageId::from_uuid(post),
            body.closed,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
