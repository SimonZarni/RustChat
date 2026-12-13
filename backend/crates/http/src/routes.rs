//! The route table: every URL the server exposes and the handler behind it.

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware::{self},
    routing::{delete, get, patch, post, put},
};
use rustchat_application::error::AppError;

use crate::ApiError;
use crate::layers::{no_store, require_allowed_origin, security_headers};
use crate::ops::{collect_http_metrics, healthz, metrics, readyz};
use crate::state::{AppState, MAX_BODY_BYTES};
use crate::{
    admin, attachments, auth, communities, conversations, messages, moderation, notifications,
    outgoing_webhooks, realtime, social, voice, webhooks,
};
pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .merge(admin_routes())
        .merge(attachments_routes())
        .merge(auth_routes())
        .merge(communities_routes())
        .merge(conversations_routes())
        .merge(messages_routes())
        .merge(moderation_routes())
        .merge(notifications_routes())
        .merge(outgoing_webhooks_routes())
        .merge(realtime_routes())
        .merge(social_routes())
        .merge(voice_routes())
        .merge(webhooks_routes())
        .fallback(|| async { ApiError::App(AppError::NotFound) })
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::apply_session_rotation,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_allowed_origin,
        ))
        .layer(middleware::map_response(no_store))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES));

    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .nest("/api/v1", api)
        // Server-to-server: authenticated by a signed body digest, not a
        // browser session, so it sits outside the cookie/Origin middleware.
        .route(
            "/webhooks/livekit",
            post(voice::livekit_webhook).layer(DefaultBodyLimit::max(voice::MAX_WEBHOOK_BYTES)),
        )
        // Incoming webhooks are called by other systems, not browsers: the
        // secret in the path is the credential, so there is no cookie or
        // `Origin` check, and the body has its own bound.
        .route(
            "/api/v1/webhooks/{webhook_id}/{secret}",
            post(webhooks::post).layer(DefaultBodyLimit::max(webhooks::MAX_POST_BYTES)),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            collect_http_metrics,
        ))
        .layer(middleware::map_response(security_headers))
        .with_state(state)
}

/// Routes served by the `admin` module.
fn admin_routes() -> Router<AppState> {
    Router::new()
        .route("/admin/users", get(admin::list_users))
        .route("/admin/audit", get(admin::audit_log))
        .route(
            "/admin/users/{user_id}/suspension",
            axum::routing::put(admin::set_suspension),
        )
}

/// Routes served by the `attachments` module.
fn attachments_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/conversations/{conversation_id}/draft/attachments",
            get(attachments::draft_attachments),
        )
        .route(
            "/conversations/{conversation_id}/attachments",
            post(attachments::reserve),
        )
        .route(
            "/attachments/{attachment_id}/preview",
            get(attachments::preview),
        )
        .route(
            "/attachments/{attachment_id}/complete",
            post(attachments::complete),
        )
        .route("/attachments/{attachment_id}", delete(attachments::cancel))
        .route(
            "/attachments/{attachment_id}/download",
            get(attachments::download),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/attachments",
            get(attachments::list_for_message).post(attachments::link_to_message),
        )
}

/// Routes served by the `auth` module.
fn auth_routes() -> Router<AppState> {
    Router::new()
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/login/mfa", post(auth::login_mfa))
        .route("/auth/mfa", get(auth::mfa_status))
        .route("/auth/mfa/totp", post(auth::begin_totp))
        .route("/auth/mfa/totp/confirm", post(auth::confirm_totp))
        .route("/auth/mfa/disable", post(auth::disable_mfa))
        .route(
            "/auth/mfa/recovery-codes",
            post(auth::regenerate_recovery_codes),
        )
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/auth/password", post(auth::change_password))
        .route("/auth/email", get(auth::email_status).put(auth::set_email))
        .route("/auth/email/resend", post(auth::resend_email_verification))
        .route("/auth/email/verify", post(auth::verify_email))
        .route(
            "/auth/password-reset/request",
            post(auth::request_password_reset),
        )
        .route(
            "/auth/password-reset/complete",
            post(auth::complete_password_reset),
        )
        .route("/auth/deactivate", post(auth::deactivate_account))
        .route("/auth/delete", post(auth::delete_account))
        .route(
            "/auth/profile",
            get(auth::profile).patch(auth::update_profile),
        )
        .route(
            "/auth/privacy",
            get(auth::privacy).patch(auth::update_privacy),
        )
        .route("/auth/username", patch(auth::update_username))
        .route("/users/{username}/profile", get(auth::user_profile))
        .route("/auth/sessions", get(auth::list_sessions))
        .route("/auth/sessions/{session_id}", delete(auth::revoke_session))
}

/// Routes served by the `communities` module.
fn communities_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/communities",
            post(communities::create).get(communities::list),
        )
        .route(
            "/communities/{community_id}",
            patch(communities::update_settings).delete(communities::delete_community),
        )
        .route(
            "/communities/{community_id}/audit",
            get(communities::audit_log),
        )
        .route(
            "/communities/{community_id}/reports",
            post(communities::create_report).get(communities::list_reports),
        )
        .route(
            "/communities/{community_id}/reports/bulk-resolve",
            post(communities::bulk_resolve_reports),
        )
        .route(
            "/communities/{community_id}/reports/{report_id}/resolve",
            post(communities::resolve_report),
        )
        .route(
            "/communities/{community_id}/ownership",
            post(communities::transfer_ownership),
        )
        .route("/communities/join", post(communities::join))
        .route(
            "/communities/{community_id}/members",
            get(communities::members).delete(communities::leave),
        )
        .route(
            "/communities/{community_id}/members/search",
            get(communities::search_members),
        )
        .route(
            "/communities/{community_id}/members/{user_id}",
            delete(communities::remove_member),
        )
        .route(
            "/communities/{community_id}/bans",
            get(communities::list_bans),
        )
        .route(
            "/communities/{community_id}/timeouts",
            get(communities::list_timeouts),
        )
        .route(
            "/communities/{community_id}/timeouts/{user_id}",
            put(communities::set_timeout).delete(communities::clear_timeout),
        )
        .route(
            "/communities/{community_id}/bans/{user_id}",
            post(communities::ban_member).delete(communities::unban_member),
        )
        .route(
            "/communities/{community_id}/invites",
            get(communities::list_invites)
                .post(communities::create_invite)
                .delete(communities::revoke_invite),
        )
        .route(
            "/communities/{community_id}/invites/{invite_id}",
            delete(communities::revoke_invite_by_id),
        )
        .route(
            "/communities/{community_id}/channels",
            get(communities::channels).post(communities::create_channel),
        )
        .route(
            "/communities/{community_id}/categories",
            get(communities::categories).post(communities::create_category),
        )
        .route(
            "/communities/{community_id}/categories/{category_id}",
            patch(communities::update_category).delete(communities::delete_category),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}",
            patch(communities::update_channel).delete(communities::delete_channel),
        )
        .route(
            "/communities/{community_id}/spam-settings",
            get(communities::get_spam_settings).put(communities::set_spam_settings),
        )
        .route(
            "/communities/{community_id}/join-controls",
            get(communities::get_join_controls).put(communities::set_join_controls),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}/slow-mode",
            get(communities::get_slow_mode).put(communities::set_slow_mode),
        )
        .route(
            "/communities/{community_id}/roles",
            get(communities::roles).post(communities::create_role),
        )
        .route(
            "/communities/{community_id}/roles/{role_id}",
            patch(communities::update_role).delete(communities::delete_role),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/roles",
            get(communities::member_role_ids),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/roles/{role_id}",
            post(communities::assign_role).delete(communities::remove_role),
        )
        .route(
            "/channels/{channel_id}/permissions/{role_id}",
            get(communities::get_channel_override).put(communities::set_channel_override),
        )
}

/// Routes served by the `conversations` module.
fn conversations_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/conversations",
            post(conversations::create).get(conversations::list),
        )
        .route("/conversations/{conversation_id}", get(conversations::get))
        .route(
            "/conversations/{conversation_id}/notification-preferences",
            get(conversations::notification_preferences)
                .put(conversations::set_notification_preferences),
        )
        .route(
            "/conversations/{conversation_id}/members",
            get(conversations::members).post(conversations::add_member),
        )
        .route(
            "/conversations/{conversation_id}/members/{user_id}",
            delete(conversations::remove_member),
        )
}

/// Routes served by the `messages` module.
fn messages_routes() -> Router<AppState> {
    Router::new()
        .route("/search/messages", get(messages::search))
        .route("/threads", get(messages::thread_inbox))
        .route(
            "/channels/{channel_id}/posts",
            get(messages::forum_posts).post(messages::create_post),
        )
        .route(
            "/channels/{channel_id}/posts/{message_id}",
            get(messages::forum_post),
        )
        .route(
            "/channels/{channel_id}/posts/{message_id}/closed",
            put(messages::set_post_closed),
        )
        .route(
            "/conversations/{conversation_id}/messages",
            post(messages::send).get(messages::list),
        )
        .route(
            "/conversations/{conversation_id}/pins",
            get(messages::pinned_messages),
        )
        .route(
            "/conversations/{conversation_id}/draft",
            get(messages::get_draft).put(messages::save_draft),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/pin",
            put(messages::pin).delete(messages::unpin),
        )
        .route(
            "/conversations/{conversation_id}/files",
            get(messages::shared_files),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}",
            axum::routing::patch(messages::edit).delete(messages::delete),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/reactions",
            put(messages::add_reaction).delete(messages::remove_reaction),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/thread",
            get(messages::thread),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/thread/follow",
            put(messages::follow_thread),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/thread/read",
            put(messages::read_thread),
        )
        .route(
            "/conversations/{conversation_id}/reactions",
            get(messages::list_reactions),
        )
        .route(
            "/conversations/{conversation_id}/read-cursor",
            put(messages::advance_read_cursor),
        )
        .route(
            "/conversations/{conversation_id}/read-cursor/rewind",
            post(messages::rewind_read_cursor),
        )
        .route(
            "/conversations/{conversation_id}/read-cursors",
            get(messages::read_cursors),
        )
        .route(
            "/conversations/{conversation_id}/delivery-cursor",
            put(messages::advance_delivery_cursor),
        )
        .route(
            "/conversations/{conversation_id}/delivery-cursors",
            get(messages::delivery_cursors),
        )
}

/// Routes served by the `moderation` module.
fn moderation_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/communities/{community_id}/members/{user_id}/moderation-history",
            get(moderation::history),
        )
        .route(
            "/communities/{community_id}/moderation/repeat-offenders",
            get(moderation::repeat_offenders),
        )
        .route(
            "/communities/{community_id}/escalation-settings",
            get(moderation::get_escalation_settings).put(moderation::set_escalation_settings),
        )
        .route(
            "/communities/{community_id}/moderation/suggestions",
            get(moderation::escalation_suggestions),
        )
        .route(
            "/communities/{community_id}/moderation/suggestions/{user_id}/dismiss",
            post(moderation::dismiss_escalation_suggestion),
        )
        .route(
            "/communities/{community_id}/moderation/members",
            get(moderation::search_members),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/notes",
            get(moderation::list_notes),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/notes/{note_id}",
            put(moderation::add_note).delete(moderation::delete_note),
        )
}

/// Routes served by the `notifications` module.
fn notifications_routes() -> Router<AppState> {
    Router::new()
        .route("/notifications", get(notifications::inbox))
        .route(
            "/notifications/push-config",
            get(notifications::push_config),
        )
        .route(
            "/notifications/push-subscriptions",
            post(notifications::save_push_subscription),
        )
        .route(
            "/notifications/push-subscriptions/{id}",
            delete(notifications::delete_push_subscription),
        )
        .route(
            "/notifications/dnd-schedule",
            get(notifications::dnd_schedule).put(notifications::set_dnd_schedule),
        )
        .route(
            "/communities/{community_id}/notification-preferences",
            get(notifications::community_preferences).put(notifications::set_community_preferences),
        )
        .route("/notifications/read-all", put(notifications::mark_all_read))
        .route(
            "/notifications/read-selected",
            put(notifications::mark_selected_read),
        )
        .route(
            "/notifications/{notification_id}/read",
            put(notifications::mark_read),
        )
}

/// Routes served by the `outgoing_webhooks` module.
fn outgoing_webhooks_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/communities/{community_id}/outgoing-webhooks",
            post(outgoing_webhooks::create).get(outgoing_webhooks::list),
        )
        .route(
            "/communities/{community_id}/outgoing-webhooks/{webhook_id}",
            delete(outgoing_webhooks::delete).put(outgoing_webhooks::update),
        )
        .route(
            "/communities/{community_id}/outgoing-webhooks/{webhook_id}/deliveries",
            get(outgoing_webhooks::deliveries),
        )
}

/// Routes served by the `realtime` module.
fn realtime_routes() -> Router<AppState> {
    Router::new().route("/realtime", get(realtime::upgrade))
}

/// Routes served by the `social` module.
fn social_routes() -> Router<AppState> {
    Router::new()
        .route("/friends", get(social::friends))
        .route(
            "/friend-requests",
            get(social::requests).post(social::send_request),
        )
        .route(
            "/friend-requests/{request_id}/accept",
            post(social::accept_request),
        )
        .route(
            "/friend-requests/{request_id}/reject",
            post(social::reject_request),
        )
        .route(
            "/friend-requests/{request_id}",
            delete(social::cancel_request),
        )
        .route("/friends/{user_id}", delete(social::remove_friend))
        .route("/blocks", get(social::blocks).post(social::block))
        .route("/blocks/{user_id}", delete(social::unblock))
}

/// Routes served by the `voice` module.
fn voice_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/conversations/{conversation_id}/voice-calls",
            get(voice::call_history).post(voice::start_call),
        )
        .route("/voice-calls", get(voice::list_calls))
        .route(
            "/voice-calls/{call_id}",
            get(voice::call_progress).delete(voice::end_call),
        )
        .route("/voice-calls/{call_id}/response", post(voice::respond_call))
        .route("/channels/{channel_id}/voice-token", post(voice::token))
        .route(
            "/channels/{channel_id}/video-restrictions",
            get(voice::video_restrictions),
        )
        .route(
            "/channels/{channel_id}/video-restrictions/{user_id}",
            put(voice::restrict_video).delete(voice::restore_video),
        )
        .route(
            "/conversations/{conversation_id}/voice-token",
            post(voice::conversation_token),
        )
}

/// Routes served by the `webhooks` module.
fn webhooks_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/communities/{community_id}/channels/{channel_id}/webhooks",
            get(webhooks::list).post(webhooks::create),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}/webhooks/{webhook_id}",
            delete(webhooks::delete),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}/webhooks/{webhook_id}/rotate",
            post(webhooks::rotate),
        )
}
