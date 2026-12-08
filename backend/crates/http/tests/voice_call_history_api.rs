mod common;

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Method, Request, StatusCode, header},
};
use base64::{Engine, engine::general_purpose::STANDARD, engine::general_purpose::URL_SAFE_NO_PAD};
use common::{Options, app, call, sign_in};
use hmac::{Hmac, KeyInit, Mac};
use http_body_util::BodyExt;
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::net::SocketAddr;
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "key";
const SECRET: &str = "secret";

fn voice_app(pool: PgPool) -> Router {
    app(
        pool,
        Options {
            voice: Some(rustchat_http::VoiceConfig {
                url: "wss://voice.example.test".into(),
                api_key: KEY.into(),
                api_secret: SECRET.into(),
            }),
            ..Options::default()
        },
    )
}

fn livekit_token(secret: &str, iss: &str, body: &str, exp_offset: i64) -> String {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let claims = json!({
        "iss": iss,
        "nbf": now - 5,
        "exp": now + exp_offset,
        "sha256": STANDARD.encode(Sha256::digest(body.as_bytes())),
    });
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(format!("{header}.{payload}").as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    format!("{header}.{payload}.{signature}")
}

async fn webhook(api: &Router, authorization: Option<&str>, body: &str) -> StatusCode {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/livekit")
        .header(header::CONTENT_TYPE, "application/webhook+json");
    if let Some(authorization) = authorization {
        builder = builder.header(header::AUTHORIZATION, authorization);
    }
    let mut request = builder.body(Body::from(body.to_owned())).unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "203.0.113.20:5000".parse::<SocketAddr>().unwrap(),
    ));
    let response = api.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let _ = response.into_body().collect().await;
    status
}

async fn signed_event(
    api: &Router,
    event: &str,
    conversation: &str,
    user: Option<Uuid>,
    at: i64,
) -> StatusCode {
    let mut payload = json!({
        "event": event,
        "room": {"name": format!("rustchat-conv-{conversation}")},
        // LiveKit's protobuf JSON encodes 64-bit integers as strings.
        "createdAt": at.to_string(),
    });
    if let Some(user) = user {
        payload["participant"] = json!({"identity": user.to_string()});
    }
    let body = payload.to_string();
    let token = livekit_token(SECRET, KEY, &body, 300);
    webhook(api, Some(&token), &body).await
}

async fn user_id(pool: &PgPool, username: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn history(api: &Router, cookie: &str, conversation: &str, query: &str) -> common::Reply {
    call(
        api,
        Method::GET,
        &format!("/api/v1/conversations/{conversation}/voice-calls{query}"),
        None,
        Some(cookie),
    )
    .await
}

async fn respond(api: &Router, cookie: &str, id: &str, response: &str) {
    let reply = call(
        api,
        Method::POST,
        &format!("/api/v1/voice-calls/{id}/response"),
        Some(json!({"response": response})),
        Some(cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.json);
}

/// Moves a freshly created call nine minutes into the past so webhook events
/// can carry realistic timestamps while still satisfying the clock checks.
async fn age_call(pool: &PgPool, id: &str) -> i64 {
    let id = Uuid::parse_str(id).unwrap();
    sqlx::query("UPDATE voice_call_invitations SET created_at=now()-interval '9 minutes 10 seconds',expires_at=now()-interval '8 minutes 25 seconds' WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    time::OffsetDateTime::now_utc().unix_timestamp() - 9 * 60
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn webhook_rejects_unsigned_tampered_expired_and_foreign_requests(pool: PgPool) {
    let api = voice_app(pool.clone());
    let body = r#"{"event":"room_finished","room":{"name":"rustchat-conv-00000000-0000-0000-0000-000000000000"}}"#;
    assert_eq!(webhook(&api, None, body).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        webhook(&api, Some("not.a.jwt"), body).await,
        StatusCode::UNAUTHORIZED
    );
    let good = livekit_token(SECRET, KEY, body, 300);
    assert_eq!(
        webhook(&api, Some(&good), body).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        webhook(&api, Some(&format!("Bearer {good}")), body).await,
        StatusCode::NO_CONTENT
    );
    // The signature commits to the exact body.
    let tampered = body.replace("room_finished", "participant_left");
    assert_eq!(
        webhook(&api, Some(&good), &tampered).await,
        StatusCode::UNAUTHORIZED
    );
    let wrong_secret = livekit_token("other-secret", KEY, body, 300);
    assert_eq!(
        webhook(&api, Some(&wrong_secret), body).await,
        StatusCode::UNAUTHORIZED
    );
    let wrong_issuer = livekit_token(SECRET, "other-key", body, 300);
    assert_eq!(
        webhook(&api, Some(&wrong_issuer), body).await,
        StatusCode::UNAUTHORIZED
    );
    let expired = livekit_token(SECRET, KEY, body, -3_600);
    assert_eq!(
        webhook(&api, Some(&expired), body).await,
        StatusCode::UNAUTHORIZED
    );
    // A session cookie is not a substitute for the signature.
    let user = sign_in(&api, "hookuser").await;
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/livekit")
        .header(header::COOKIE, user)
        .body(Body::from(body))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "203.0.113.20:5000".parse::<SocketAddr>().unwrap(),
    ));
    assert_eq!(
        api.clone().oneshot(request).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    // Unconfigured voice is reported rather than silently accepted.
    let no_voice = app(pool, Options::default());
    assert_eq!(
        webhook(&no_voice, Some(&good), body).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn duration_is_recorded_only_from_the_connected_audio_session(pool: PgPool) {
    let api = voice_app(pool.clone());
    let caller = sign_in(&api, "durcaller").await;
    let callee = sign_in(&api, "durcallee").await;
    let direct = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"durcallee"})),
        Some(&caller),
    )
    .await;
    let conversation = direct.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let caller_id = user_id(&pool, "durcaller").await;
    let callee_id = user_id(&pool, "durcallee").await;

    // Call 1: answered. The invitation expiry must not become the duration.
    let started = call(
        &api,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/voice-calls"),
        None,
        Some(&caller),
    )
    .await;
    let first = started.json["id"].as_str().unwrap().to_owned();
    respond(&api, &callee, &first, "accepted").await;
    let base = age_call(&pool, &first).await;
    // Accepted but nobody has joined audio yet: no duration is invented.
    let row = &history(&api, &caller, &conversation, "").await.json["calls"][0];
    assert_eq!(row["status"], "answered");
    assert!(
        row["duration_secs"].is_null() && row["connected_at"].is_null(),
        "{row}"
    );

    assert_eq!(
        signed_event(
            &api,
            "participant_joined",
            &conversation,
            Some(caller_id),
            base
        )
        .await,
        StatusCode::NO_CONTENT
    );
    // A lone participant is not a connected call.
    let row = &history(&api, &caller, &conversation, "").await.json["calls"][0];
    assert!(
        row["duration_secs"].is_null() && row["connected_at"].is_null(),
        "{row}"
    );
    // Duplicate delivery of the same event is harmless.
    assert_eq!(
        signed_event(
            &api,
            "participant_joined",
            &conversation,
            Some(caller_id),
            base
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        signed_event(
            &api,
            "participant_joined",
            &conversation,
            Some(callee_id),
            base + 20
        )
        .await,
        StatusCode::NO_CONTENT
    );
    // Connected but still running: no duration yet.
    let row = &history(&api, &callee, &conversation, "").await.json["calls"][0];
    assert!(row["connected_at"].is_string(), "{row}");
    assert!(row["duration_secs"].is_null(), "{row}");
    // One person leaving does not end the session.
    assert_eq!(
        signed_event(
            &api,
            "participant_left",
            &conversation,
            Some(caller_id),
            base + 200
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert!(
        history(&api, &callee, &conversation, "").await.json["calls"][0]["duration_secs"].is_null()
    );
    assert_eq!(
        signed_event(
            &api,
            "participant_left",
            &conversation,
            Some(callee_id),
            base + 260
        )
        .await,
        StatusCode::NO_CONTENT
    );
    for cookie in [&caller, &callee] {
        let row = &history(&api, cookie, &conversation, "").await.json["calls"][0];
        assert_eq!(row["duration_secs"], 240, "{row}");
    }
    // Late or repeated events for a finished session change nothing.
    assert_eq!(
        signed_event(
            &api,
            "participant_left",
            &conversation,
            Some(callee_id),
            base + 999
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        signed_event(&api, "room_finished", &conversation, None, base + 999).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        history(&api, &caller, &conversation, "").await.json["calls"][0]["duration_secs"],
        240
    );

    // Call 2: declined, so audio never connects and has no duration.
    let second = call(
        &api,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/voice-calls"),
        None,
        Some(&caller),
    )
    .await
    .json["id"]
        .as_str()
        .unwrap()
        .to_owned();
    respond(&api, &callee, &second, "declined").await;
    // A declined recipient who wanders into the room is not a participant.
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    for user in [caller_id, callee_id] {
        assert_eq!(
            signed_event(&api, "participant_joined", &conversation, Some(user), now).await,
            StatusCode::NO_CONTENT
        );
    }
    let rows = history(&api, &caller, &conversation, "").await.json["calls"].clone();
    assert_eq!(rows[0]["id"], second);
    assert_eq!(rows[0]["status"], "declined");
    assert!(
        rows[0]["connected_at"].is_null() && rows[0]["duration_secs"].is_null(),
        "{}",
        rows[0]
    );
    assert_eq!(rows[1]["duration_secs"], 240);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn room_finished_closes_a_session_whose_leave_events_never_arrived(pool: PgPool) {
    let api = voice_app(pool.clone());
    let caller = sign_in(&api, "fincaller").await;
    let callee = sign_in(&api, "fincallee").await;
    let direct = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"fincallee"})),
        Some(&caller),
    )
    .await;
    let conversation = direct.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let started = call(
        &api,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/voice-calls"),
        None,
        Some(&caller),
    )
    .await;
    let id = started.json["id"].as_str().unwrap().to_owned();
    respond(&api, &callee, &id, "accepted").await;
    let base = age_call(&pool, &id).await;
    for (name, offset) in [("fincaller", 0), ("fincallee", 15)] {
        let uid = user_id(&pool, name).await;
        assert_eq!(
            signed_event(
                &api,
                "participant_joined",
                &conversation,
                Some(uid),
                base + offset
            )
            .await,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        signed_event(&api, "room_finished", &conversation, None, base + 135).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        history(&api, &caller, &conversation, "").await.json["calls"][0]["duration_secs"],
        120
    );
    // A numeric timestamp is accepted too; an unreadable one is refused.
    for (created_at, expected) in [
        (json!(base), StatusCode::NO_CONTENT),
        (json!("soon"), StatusCode::BAD_REQUEST),
    ] {
        let body = json!({"event":"room_finished","room":{"name":format!("rustchat-conv-{conversation}")},"createdAt":created_at}).to_string();
        let token = livekit_token(SECRET, KEY, &body, 300);
        assert_eq!(webhook(&api, Some(&token), &body).await, expected);
    }
    // Events for community voice rooms or unknown shapes are ignored, not errors.
    let body = json!({"event":"room_finished","room":{"name":format!("rustchat-{}", Uuid::nil())}})
        .to_string();
    let token = livekit_token(SECRET, KEY, &body, 300);
    assert_eq!(
        webhook(&api, Some(&token), &body).await,
        StatusCode::NO_CONTENT
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn history_pages_with_a_stable_composite_cursor(pool: PgPool) {
    let api = voice_app(pool.clone());
    let caller = sign_in(&api, "pagecaller").await;
    sign_in(&api, "pagepeer").await;
    let direct = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"pagepeer"})),
        Some(&caller),
    )
    .await;
    let conversation = direct.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let conversation_uuid = Uuid::parse_str(&conversation).unwrap();
    let caller_id = user_id(&pool, "pagecaller").await;
    // 130 calls, ten of which share one timestamp, to exercise ties.
    sqlx::query("INSERT INTO voice_call_invitations(id,conversation_id,caller_id,created_at,expires_at,ended_at) SELECT gen_random_uuid(),$1,$2,base.t+(CASE WHEN g<=10 THEN 60 ELSE g END)*interval '1 minute',base.t+(CASE WHEN g<=10 THEN 60 ELSE g END)*interval '1 minute'+interval '45 seconds',base.t+(CASE WHEN g<=10 THEN 60 ELSE g END)*interval '1 minute'+interval '45 seconds' FROM generate_series(1,130) g,(SELECT now()-interval '1 day' AS t) base")
        .bind(conversation_uuid)
        .bind(caller_id)
        .execute(&pool)
        .await
        .unwrap();

    let first = history(&api, &caller, &conversation, "?limit=50").await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.json);
    let mut seen: Vec<String> = ids(&first.json);
    assert_eq!(seen.len(), 50);
    let mut cursor = first.json["next_cursor"].as_str().unwrap().to_owned();

    // A new call arrives between two page requests; older pages are unaffected.
    sqlx::query("INSERT INTO voice_call_invitations(id,conversation_id,caller_id,created_at,expires_at,ended_at) VALUES(gen_random_uuid(),$1,$2,now(),now()+interval '45 seconds',now())")
        .bind(conversation_uuid)
        .bind(caller_id)
        .execute(&pool)
        .await
        .unwrap();

    loop {
        let page = history(
            &api,
            &caller,
            &conversation,
            &format!("?limit=50&before={cursor}"),
        )
        .await;
        assert_eq!(page.status, StatusCode::OK, "{:?}", page.json);
        seen.extend(ids(&page.json));
        match page.json["next_cursor"].as_str() {
            Some(next) => cursor = next.to_owned(),
            None => break,
        }
    }
    assert_eq!(seen.len(), 130, "no call is skipped");
    let unique: std::collections::HashSet<_> = seen.iter().collect();
    assert_eq!(unique.len(), 130, "no call is repeated");
    // The newer call shows up at the top of a fresh first page.
    assert_eq!(
        history(&api, &caller, &conversation, "?limit=1").await.json["calls"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    for bad in [
        "?limit=0",
        "?limit=101",
        "?before=garbage",
        "?before=1_not-a-uuid",
        "?before=-",
    ] {
        assert_eq!(
            history(&api, &caller, &conversation, bad).await.status,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    let outsider = sign_in(&api, "pageoutsider").await;
    assert_eq!(
        history(&api, &outsider, &conversation, "").await.status,
        StatusCode::NOT_FOUND
    );
}

fn ids(body: &Value) -> Vec<String> {
    body["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["id"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn group_outcomes_hide_blocked_members_and_people_who_left(pool: PgPool) {
    let api = voice_app(pool.clone());
    let caller = sign_in(&api, "outcaller").await;
    let joined = sign_in(&api, "outjoined").await;
    let declined = sign_in(&api, "outdeclined").await;
    let silent = sign_in(&api, "outsilent").await;
    let group = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["outjoined","outdeclined","outsilent"]})),
        Some(&caller),
    )
    .await;
    assert_eq!(group.status, StatusCode::CREATED, "{:?}", group.json);
    let conversation = group.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let started = call(
        &api,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/voice-calls"),
        None,
        Some(&caller),
    )
    .await;
    let id = started.json["id"].as_str().unwrap().to_owned();
    respond(&api, &joined, &id, "accepted").await;
    respond(&api, &declined, &id, "declined").await;

    let outcome =
        history(&api, &caller, &conversation, "").await.json["calls"][0]["outcome"].clone();
    assert_eq!(outcome["recipients"], 3, "{outcome}");
    assert_eq!(outcome["declined"], 1);
    assert_eq!(outcome["no_answer"], 1);
    assert_eq!(outcome["accepted"][0]["username"], "outjoined");

    // The caller blocks the member who declined: that member disappears from
    // the caller's counts, while another recipient's view is unchanged.
    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"outdeclined"})),
            Some(&caller)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let outcome =
        history(&api, &caller, &conversation, "").await.json["calls"][0]["outcome"].clone();
    assert_eq!(outcome["recipients"], 2, "{outcome}");
    assert_eq!(outcome["declined"], 0);
    let other = history(&api, &joined, &conversation, "").await.json["calls"][0]["outcome"].clone();
    assert_eq!(other["recipients"], 3, "{other}");

    // A blocked member who accepted is not named to the person who blocked them.
    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"outjoined"})),
            Some(&silent)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let hidden =
        history(&api, &silent, &conversation, "").await.json["calls"][0]["outcome"].clone();
    assert!(
        hidden["accepted"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["username"] != "outjoined"),
        "{hidden}"
    );

    // Members who left the group are no longer counted.
    sqlx::query("DELETE FROM conversation_members WHERE conversation_id=$1 AND user_id=$2")
        .bind(Uuid::parse_str(&conversation).unwrap())
        .bind(user_id(&pool, "outsilent").await)
        .execute(&pool)
        .await
        .unwrap();
    let outcome =
        history(&api, &caller, &conversation, "").await.json["calls"][0]["outcome"].clone();
    assert_eq!(outcome["recipients"], 1, "{outcome}");
}
