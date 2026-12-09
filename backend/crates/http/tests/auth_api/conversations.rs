//! Direct and group conversations.

use axum::http::{Method, StatusCode};
use rustchat_application::auth::RegistrationPolicy;
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::harness::{
    Call, ORIGIN, app, app_with_member_limit, authed, get, login_cookie, register, send,
};
#[sqlx::test(migrator = "MIGRATOR")]
async fn direct_conversations_are_created_once_and_hidden_from_non_members(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    register(&app, "bobby").await;
    register(&app, "carol").await;
    register(&app, "david").await;
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let david = login_cookie(&app, "david").await;

    let first = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct", "username":"Bobby"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.json);
    let again = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct", "username":"bobby"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(again.status, StatusCode::CREATED);
    assert_eq!(
        again.json["conversation"]["id"],
        first.json["conversation"]["id"]
    );
    let id = first.json["conversation"]["id"].as_str().unwrap();

    let second = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct", "username":"carol"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(second.status, StatusCode::CREATED);

    let page_one = get(&app, "/api/v1/conversations?limit=1", Some(&alice)).await;
    assert_eq!(page_one.status, StatusCode::OK);
    assert_eq!(page_one.json["conversations"].as_array().unwrap().len(), 1);
    let cursor = page_one.json["next_cursor"].as_str().unwrap();
    let page_two = get(
        &app,
        &format!("/api/v1/conversations?limit=1&before={cursor}"),
        Some(&alice),
    )
    .await;
    assert_eq!(page_two.status, StatusCode::OK);
    assert_eq!(page_two.json["conversations"].as_array().unwrap().len(), 1);
    assert_ne!(
        page_one.json["conversations"][0]["id"],
        page_two.json["conversations"][0]["id"]
    );

    let hidden = get(&app, &format!("/api/v1/conversations/{id}"), Some(&david)).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    let visible = get(&app, &format!("/api/v1/conversations/{id}"), Some(&bobby)).await;
    assert_eq!(visible.status, StatusCode::OK);
    assert_eq!(
        visible.json["conversation"]["members"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let member_profiles = get(
        &app,
        &format!("/api/v1/conversations/{id}/members"),
        Some(&bobby),
    )
    .await;
    assert_eq!(member_profiles.status, StatusCode::OK);
    let usernames = member_profiles.json["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["username"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(usernames, vec!["alice", "bobby"]);
    let hidden_profiles = get(
        &app,
        &format!("/api/v1/conversations/{id}/members"),
        Some(&david),
    )
    .await;
    assert_eq!(hidden_profiles.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn groups_can_be_named_when_created_and_the_name_is_validated(pool: PgPool) {
    let app = app(pool);
    for username in ["alice", "bobby", "carol"] {
        register(&app, username).await;
    }
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let create = |body: Value| {
        let app = &app;
        let alice = &alice;
        async move {
            send(
                app,
                Call {
                    method: Method::POST,
                    uri: "/api/v1/conversations",
                    body: Some(body),
                    cookie: Some(alice),
                    origin: Some(ORIGIN),
                },
            )
            .await
        }
    };

    let named =
        create(json!({"type":"group","usernames":["bobby","carol"],"name":"  Weekend plans  "}))
            .await;
    assert_eq!(named.status, StatusCode::CREATED, "{:?}", named.json);
    assert_eq!(
        named.json["conversation"]["name"], "Weekend plans",
        "names are trimmed"
    );
    let id = named.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Every member sees the name in the list and when fetching the conversation.
    let listed = get(&app, "/api/v1/conversations", Some(&bobby)).await;
    assert_eq!(listed.json["conversations"][0]["name"], "Weekend plans");
    let fetched = get(&app, &format!("/api/v1/conversations/{id}"), Some(&bobby)).await;
    assert_eq!(fetched.json["conversation"]["name"], "Weekend plans");

    // Naming is optional, and a direct conversation has no name.
    let unnamed = create(json!({"type":"group","usernames":["bobby","carol"]})).await;
    assert_eq!(unnamed.status, StatusCode::CREATED);
    assert!(unnamed.json["conversation"]["name"].is_null());
    let direct = create(json!({"type":"direct","username":"bobby"})).await;
    assert_eq!(direct.status, StatusCode::CREATED);
    assert!(direct.json["conversation"]["name"].is_null());

    // Invalid names are rejected before anything is created.
    for invalid in [
        json!(""),
        json!("   "),
        json!(
            "two
lines"
        ),
        json!("x".repeat(81)),
        json!(7),
    ] {
        let rejected =
            create(json!({"type":"group","usernames":["bobby","carol"],"name":invalid})).await;
        assert!(
            rejected.status == StatusCode::UNPROCESSABLE_ENTITY
                || rejected.status == StatusCode::BAD_REQUEST,
            "{invalid:?} gave {:?}",
            rejected.status
        );
    }
    let after = get(&app, "/api/v1/conversations", Some(&bobby)).await;
    assert_eq!(
        after.json["conversations"].as_array().unwrap().len(),
        3,
        "rejected requests created nothing"
    );

    // A name on a direct conversation is not accepted.
    let direct_named = create(json!({"type":"direct","username":"carol","name":"Nope"})).await;
    assert!(direct_named.status.is_client_error());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn group_membership_is_scoped_and_respects_the_configured_cap(pool: PgPool) {
    let app = app_with_member_limit(pool, RegistrationPolicy::Open, 3);
    for username in ["alice", "bobby", "carol", "david"] {
        register(&app, username).await;
    }
    let alice = login_cookie(&app, "alice").await;
    let david = login_cookie(&app, "david").await;
    let bobby = login_cookie(&app, "bobby").await;
    let carol = login_cookie(&app, "carol").await;
    let group = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"group", "usernames":["bobby", "carol"]})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(group.status, StatusCode::CREATED, "{:?}", group.json);
    let id = group.json["conversation"]["id"].as_str().unwrap();

    let over_limit = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"group", "usernames":["bobby", "carol", "david"]})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(over_limit.status, StatusCode::UNPROCESSABLE_ENTITY);

    let add = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{id}/members"),
            body: Some(json!({"username":"david"})),
            cookie: Some(&carol),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(
        add.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "member cap should apply to additions"
    );

    let denied = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{id}/members"),
            body: Some(json!({"username":"david"})),
            cookie: Some(&david),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(
        denied.status,
        StatusCode::NOT_FOUND,
        "non-members cannot add members"
    );

    let bobby_id = get(&app, "/api/v1/auth/me", Some(&bobby)).await.json["user"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let remove = authed(
        &app,
        Method::DELETE,
        &format!("/api/v1/conversations/{id}/members/{bobby_id}"),
        &alice,
    )
    .await;
    assert_eq!(remove.status, StatusCode::NO_CONTENT);
    let add = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{id}/members"),
            body: Some(json!({"username":"david"})),
            cookie: Some(&carol),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(add.status, StatusCode::NO_CONTENT);
    assert_eq!(
        get(&app, &format!("/api/v1/conversations/{id}"), Some(&david))
            .await
            .status,
        StatusCode::OK
    );
}
