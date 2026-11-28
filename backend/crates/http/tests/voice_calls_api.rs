mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Default)]
struct CapturedPush(tokio::sync::Mutex<Vec<String>>);

#[async_trait::async_trait]
impl rustchat_application::ports::WebPushDelivery for CapturedPush {
    fn public_key(&self) -> String {
        "test".into()
    }
    async fn send(
        &self,
        _: &rustchat_application::ports::WebPushSubscription,
        payload: &str,
    ) -> Result<bool, rustchat_application::error::AppError> {
        self.0.lock().await.push(payload.to_owned());
        Ok(true)
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn call_push_only_delivers_pending_calls_to_eligible_recipients(pool: PgPool) {
    use rustchat_application::notifications::NotificationService;
    use rustchat_domain::identity::UserId;
    use rustchat_infrastructure::postgres::PgNotificationRepository;
    use std::sync::Arc;

    let api = app(
        pool.clone(),
        Options {
            voice: Some(rustchat_http::VoiceConfig {
                url: "wss://voice.example.test".into(),
                api_key: "key".into(),
                api_secret: "secret".into(),
            }),
            ..Options::default()
        },
    );
    let caller = sign_in(&api, "pushcaller").await;
    let recipient = sign_in(&api, "pushrecipient").await;
    let user_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username = 'pushrecipient'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO web_push_subscriptions(id,user_id,endpoint,p256dh,auth_secret) VALUES ($1,$2,'https://fcm.googleapis.com/test','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','bbbbbbbbbbbbbbbb')").bind(Uuid::nil()).bind(user_id).execute(&pool).await.unwrap();
    let captured = Arc::new(CapturedPush::default());
    let service = NotificationService::new(Arc::new(PgNotificationRepository::new(pool.clone())))
        .with_push_delivery(captured.clone());
    let direct = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"pushrecipient"})),
        Some(&caller),
    )
    .await;
    let conversation = direct.json["conversation"]["id"].as_str().unwrap();
    let created = call(
        &api,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/voice-calls"),
        None,
        Some(&caller),
    )
    .await;
    let call_id = Uuid::parse_str(created.json["id"].as_str().unwrap()).unwrap();
    service
        .dispatch_voice_call_push(UserId::from_uuid(user_id), call_id)
        .await
        .unwrap();
    let sent = captured.0.lock().await;
    assert_eq!(sent.len(), 1);
    let payload: serde_json::Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(payload["url"], format!("/?voice_call={call_id}"));
    assert!(payload["expires_at"].as_str().is_some());
    drop(sent);
    call(
        &api,
        Method::POST,
        &format!("/api/v1/voice-calls/{call_id}/response"),
        Some(json!({"response":"declined"})),
        Some(&recipient),
    )
    .await;
    service
        .dispatch_voice_call_push(UserId::from_uuid(user_id), call_id)
        .await
        .unwrap();
    assert_eq!(captured.0.lock().await.len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn missed_calls_enter_inbox_once_and_appear_in_call_history(pool: PgPool) {
    use rustchat_application::notifications::NotificationService;
    use rustchat_infrastructure::postgres::PgNotificationRepository;
    use std::sync::Arc;

    let api = app(
        pool.clone(),
        Options {
            voice: Some(rustchat_http::VoiceConfig {
                url: "wss://voice.example.test".into(),
                api_key: "key".into(),
                api_secret: "secret".into(),
            }),
            ..Options::default()
        },
    );
    let caller = sign_in(&api, "historycaller").await;
    let recipient = sign_in(&api, "historyrecipient").await;
    let outsider = sign_in(&api, "historyoutsider").await;
    let direct = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"historyrecipient"})),
        Some(&caller),
    )
    .await;
    let conversation = direct.json["conversation"]["id"].as_str().unwrap();
    let path = format!("/api/v1/conversations/{conversation}/voice-calls");
    let started = call(&api, Method::POST, &path, None, Some(&caller)).await;
    let id = Uuid::parse_str(started.json["id"].as_str().unwrap()).unwrap();
    sqlx::query("UPDATE voice_call_invitations SET created_at=now()-interval '1 minute',expires_at=now()-interval '10 seconds' WHERE id=$1").bind(id).execute(&pool).await.unwrap();
    let service = NotificationService::new(Arc::new(PgNotificationRepository::new(pool.clone())));
    assert_eq!(service.materialize_missed_calls().await.unwrap().len(), 1);
    assert!(service.materialize_missed_calls().await.unwrap().is_empty());
    let inbox = call(
        &api,
        Method::GET,
        "/api/v1/notifications?limit=50",
        None,
        Some(&recipient),
    )
    .await;
    assert_eq!(inbox.json["notifications"][0]["kind"], "missed_call");
    assert_eq!(
        inbox.json["notifications"][0]["conversation_id"],
        conversation
    );
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&recipient))
            .await
            .json["calls"][0]["status"],
        "missed"
    );
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&caller))
            .await
            .json["calls"][0]["status"],
        "unanswered"
    );
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn call_invitations_are_private_expire_and_allow_accept_decline_and_redial(pool: PgPool) {
    let api = app(
        pool.clone(),
        Options {
            voice: Some(rustchat_http::VoiceConfig {
                url: "wss://voice.example.test".into(),
                api_key: "key".into(),
                api_secret: "secret".into(),
            }),
            ..Options::default()
        },
    );
    let caller = sign_in(&api, "callalice").await;
    let recipient = sign_in(&api, "callbobby").await;
    let stranger = sign_in(&api, "callstranger").await;
    let direct = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"callbobby"})),
        Some(&caller),
    )
    .await;
    assert_eq!(direct.status, StatusCode::CREATED);
    let conversation = direct.json["conversation"]["id"].as_str().unwrap();
    let start = format!("/api/v1/conversations/{conversation}/voice-calls");
    assert_eq!(
        call(&api, Method::POST, &start, None, Some(&stranger))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let created = call(&api, Method::POST, &start, None, Some(&caller)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json);
    let id = created.json["id"].as_str().unwrap();
    assert_eq!(
        call(&api, Method::POST, &start, None, Some(&caller))
            .await
            .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(
            &api,
            Method::GET,
            "/api/v1/voice-calls",
            None,
            Some(&stranger)
        )
        .await
        .json["calls"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let incoming = call(
        &api,
        Method::GET,
        "/api/v1/voice-calls",
        None,
        Some(&recipient),
    )
    .await;
    assert_eq!(incoming.json["calls"][0]["id"], id);
    assert_eq!(incoming.json["calls"][0]["response"], "pending");
    let path = format!("/api/v1/voice-calls/{id}");
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&stranger))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &api,
            Method::POST,
            &format!("{path}/response"),
            Some(json!({"response":"accepted"})),
            Some(&stranger)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let accepted = call(
        &api,
        Method::POST,
        &format!("{path}/response"),
        Some(json!({"response":"accepted"})),
        Some(&recipient),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(accepted.json["conversation_id"], conversation);
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&caller))
            .await
            .json["accepted"],
        1
    );
    assert_eq!(
        call(
            &api,
            Method::POST,
            &format!("{path}/response"),
            Some(json!({"response":"accepted"})),
            Some(&recipient)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&api, Method::DELETE, &path, None, Some(&recipient))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&api, Method::DELETE, &path, None, Some(&caller))
            .await
            .status,
        StatusCode::NO_CONTENT
    );

    let declined = call(&api, Method::POST, &start, None, Some(&caller)).await;
    let decline_id = declined.json["id"].as_str().unwrap();
    let decline_path = format!("/api/v1/voice-calls/{decline_id}");
    assert_eq!(
        call(
            &api,
            Method::POST,
            &format!("{decline_path}/response"),
            Some(json!({"response":"declined"})),
            Some(&recipient)
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        call(&api, Method::GET, &decline_path, None, Some(&caller))
            .await
            .json["declined"],
        1
    );
    let expired = call(&api, Method::POST, &start, None, Some(&caller)).await;
    assert_eq!(expired.status, StatusCode::CREATED);
    let expired_id = expired.json["id"].as_str().unwrap();
    sqlx::query("UPDATE voice_call_invitations SET created_at=now()-interval '1 minute',expires_at=now()-interval '10 seconds' WHERE id=$1").bind(Uuid::parse_str(expired_id).unwrap()).execute(&pool).await.unwrap();
    let inbox = call(
        &api,
        Method::GET,
        "/api/v1/voice-calls",
        None,
        Some(&recipient),
    )
    .await;
    assert_eq!(inbox.json["calls"][0]["response"], "missed");
    let expired_path = format!("/api/v1/voice-calls/{expired_id}/response");
    assert_eq!(
        call(
            &api,
            Method::POST,
            &expired_path,
            Some(json!({"response":"accepted"})),
            Some(&recipient)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &api,
            Method::POST,
            &expired_path,
            Some(json!({"response":"dismissed"})),
            Some(&recipient)
        )
        .await
        .status,
        StatusCode::OK
    );
    assert!(
        call(
            &api,
            Method::GET,
            "/api/v1/voice-calls",
            None,
            Some(&recipient)
        )
        .await
        .json["calls"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        call(&api, Method::POST, &start, None, Some(&caller))
            .await
            .status,
        StatusCode::CREATED
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn group_calls_respect_blocks_membership_and_cancellation(pool: PgPool) {
    let api = app(
        pool.clone(),
        Options {
            voice: Some(rustchat_http::VoiceConfig {
                url: "wss://voice.example.test".into(),
                api_key: "key".into(),
                api_secret: "secret".into(),
            }),
            ..Options::default()
        },
    );
    let caller = sign_in(&api, "groupcaller").await;
    let first = sign_in(&api, "groupfirst").await;
    let second = sign_in(&api, "groupsecond").await;
    let stranger = sign_in(&api, "groupstranger").await;
    let group = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["groupfirst","groupsecond"]})),
        Some(&caller),
    )
    .await;
    assert_eq!(group.status, StatusCode::CREATED, "{:?}", group.json);
    let conversation = group.json["conversation"]["id"].as_str().unwrap();
    let start = format!("/api/v1/conversations/{conversation}/voice-calls");
    let created = call(&api, Method::POST, &start, None, Some(&caller)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json);
    let id = created.json["id"].as_str().unwrap();
    for recipient in [&first, &second] {
        assert_eq!(
            call(
                &api,
                Method::GET,
                "/api/v1/voice-calls",
                None,
                Some(recipient)
            )
            .await
            .json["calls"][0]["id"],
            id
        );
    }
    assert!(
        call(
            &api,
            Method::GET,
            "/api/v1/voice-calls",
            None,
            Some(&stranger)
        )
        .await
        .json["calls"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        call(
            &api,
            Method::DELETE,
            &format!("/api/v1/voice-calls/{id}"),
            None,
            Some(&caller)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::GET, "/api/v1/voice-calls", None, Some(&first))
            .await
            .json["calls"][0]["response"],
        "missed"
    );
    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"groupfirst"})),
            Some(&caller)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let next = call(&api, Method::POST, &start, None, Some(&caller)).await;
    assert_eq!(next.status, StatusCode::CREATED, "{:?}", next.json);
    assert!(
        call(&api, Method::GET, "/api/v1/voice-calls", None, Some(&first))
            .await
            .json["calls"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let other = call(
        &api,
        Method::GET,
        "/api/v1/voice-calls",
        None,
        Some(&second),
    )
    .await;
    assert_eq!(other.json["calls"][0]["id"], next.json["id"]);
    let no_voice = app(pool, Options::default());
    assert_eq!(
        call(&no_voice, Method::POST, &start, None, Some(&caller))
            .await
            .status,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn blocked_direct_conversations_cannot_start_or_join_voice(pool: PgPool) {
    let api = app(
        pool,
        Options {
            voice: Some(rustchat_http::VoiceConfig {
                url: "wss://voice.example.test".into(),
                api_key: "key".into(),
                api_secret: "secret".into(),
            }),
            ..Options::default()
        },
    );
    let caller = sign_in(&api, "blockedcaller").await;
    let recipient = sign_in(&api, "blockedrecipient").await;
    let direct = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"blockedrecipient"})),
        Some(&caller),
    )
    .await;
    let conversation = direct.json["conversation"]["id"].as_str().unwrap();
    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"blockedcaller"})),
            Some(&recipient)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &api,
            Method::POST,
            &format!("/api/v1/conversations/{conversation}/voice-calls"),
            None,
            Some(&caller)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &api,
            Method::POST,
            &format!("/api/v1/conversations/{conversation}/voice-token"),
            None,
            Some(&caller)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
}
