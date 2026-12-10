//! Community invites, channels and roles.

mod lifecycle;
mod roles;
mod setup;

use axum::http::{Method, StatusCode};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::harness::Reply;
use crate::harness::{Call, ORIGIN, app, get, login_cookie, register, send};
use axum::Router;

/// What later stages need from the community built in the first one.
struct Scene {
    app: Router,
    pool: PgPool,
    alice: String,
    bobby: String,
    carol: String,
    community_id: String,
    channel_id: String,
    conversation_id: String,
    channels_uri: String,
    second_channel: Reply,
    second_channel_uri: String,
}

struct Invites {
    carol_id: String,
    invite_uri: String,
}

// One scenario, run in order: each stage builds on the state left by the one before.
#[sqlx::test(migrator = "MIGRATOR")]
async fn community_invites_channels_and_roles_enforce_membership_permissions(pool: PgPool) {
    let scene = setup::channels_and_categories(pool).await;
    let invites = setup::invites_and_membership(&scene).await;
    let bobby_id = roles::roles_and_overrides(&scene, &invites).await;
    lifecycle::invites_ownership_and_deletion(&scene, &invites, &bobby_id).await;
}
