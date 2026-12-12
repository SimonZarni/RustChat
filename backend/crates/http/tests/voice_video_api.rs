//! Which media sources voice tokens grant when video is on or off.

mod common;

use axum::{
    Router,
    http::{Method, StatusCode},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;

fn api(pool: PgPool, video: bool) -> Router {
    app(
        pool,
        Options {
            voice: Some(rustchat_http::VoiceConfig {
                url: "wss://voice.example.test".into(),
                api_key: "test-api-key".into(),
                api_secret: "test-secret-with-enough-entropy".into(),
            }),
            video,
            ..Options::default()
        },
    )
}

/// The sources inside the signed token, checked against the ones the response lists.
async fn granted(api: &Router, path: &str, cookie: &str) -> Value {
    let issued = call(api, Method::POST, path, None, Some(cookie)).await;
    assert_eq!(issued.status, StatusCode::OK, "{:?}", issued.json);
    let jwt = issued.json["token"].as_str().unwrap();
    let payload = URL_SAFE_NO_PAD
        .decode(jwt.split('.').nth(1).unwrap())
        .unwrap();
    let claims: Value = serde_json::from_slice(&payload).unwrap();
    assert_eq!(claims["video"]["canPublishSources"], issued.json["sources"]);
    issued.json["sources"].clone()
}

struct VoiceRoom {
    community: String,
    path: String,
    owner: String,
    member: String,
}

/// A voice channel with an owner and one ordinary member.
async fn voice_room(api: &Router) -> VoiceRoom {
    let owner = sign_in(api, "videoowner").await;
    let member = sign_in(api, "videomember").await;
    let created = call(
        api,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Video Space"})),
        Some(&owner),
    )
    .await;
    let community = created.json["community"]["id"].as_str().unwrap().to_owned();
    let invite = call(
        api,
        Method::POST,
        &format!("/api/v1/communities/{community}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":1})),
        Some(&owner),
    )
    .await;
    let joined = call(
        api,
        Method::POST,
        "/api/v1/communities/join",
        Some(json!({"invite_code":invite.json["invite_code"]})),
        Some(&member),
    )
    .await;
    assert_eq!(joined.status, StatusCode::OK, "{:?}", joined.json);
    let channel = call(
        api,
        Method::POST,
        &format!("/api/v1/communities/{community}/channels"),
        Some(json!({"name":"stage","channel_type":"voice"})),
        Some(&owner),
    )
    .await;
    let channel = channel.json["channel"]["id"].as_str().unwrap();
    VoiceRoom {
        path: format!("/api/v1/channels/{channel}/voice-token"),
        community,
        owner,
        member,
    }
}

async fn direct_call_path(api: &Router, caller: &str) -> String {
    sign_in(api, "videopeer").await;
    let direct = call(
        api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"videopeer"})),
        Some(caller),
    )
    .await;
    let id = direct.json["conversation"]["id"].as_str().unwrap();
    format!("/api/v1/conversations/{id}/voice-token")
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn video_off_issues_audio_only_tokens(pool: PgPool) {
    let api = api(pool, false);
    let room = voice_room(&api).await;
    let direct = direct_call_path(&api, &room.owner).await;
    assert_eq!(
        granted(&api, &room.path, &room.owner).await,
        json!(["microphone"])
    );
    assert_eq!(
        granted(&api, &direct, &room.owner).await,
        json!(["microphone"])
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn channel_video_needs_an_explicit_permission(pool: PgPool) {
    let api = api(pool, true);
    let room = voice_room(&api).await;
    let direct = direct_call_path(&api, &room.owner).await;
    let everything = json!(["microphone", "camera", "screen_share"]);

    assert_eq!(granted(&api, &room.path, &room.owner).await, everything);
    assert_eq!(granted(&api, &direct, &room.owner).await, everything);
    assert_eq!(
        granted(&api, &room.path, &room.member).await,
        json!(["microphone"])
    );

    let roles = call(
        &api,
        Method::GET,
        &format!("/api/v1/communities/{}/roles", room.community),
        None,
        Some(&room.owner),
    )
    .await;
    let default_role = roles.json["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|role| role["is_default"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let channel_override = room
        .path
        .replace("voice-token", &format!("permissions/{default_role}"));
    let allowed = call(
        &api,
        Method::PUT,
        &channel_override,
        Some(json!({"allow":1024,"deny":0})),
        Some(&room.owner),
    )
    .await;
    assert_eq!(allowed.status, StatusCode::NO_CONTENT, "{:?}", allowed.json);
    assert_eq!(
        granted(&api, &room.path, &room.member).await,
        json!(["microphone", "camera"])
    );
}
