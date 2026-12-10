//! Who can find what.

use super::*;

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_readable_messages_are_found(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "authalice").await;
    let bob = sign_in(&api, "authbob").await;
    let carol = sign_in(&api, "authcarol").await;
    let dm = direct(&api, &alice, "authbob").await;
    send(&api, &alice, &dm, "the secret launch codes").await;
    let group = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["authbob"],"name":"Planning"})),
        Some(&alice),
    )
    .await;
    let group_id = group.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    send(&api, &alice, &group_id, "group secret schedule").await;

    // Members find their messages; an outsider finds nothing and cannot probe by conversation.
    assert_eq!(ids(&search(&api, &bob, "q=secret").await.json).len(), 2);
    let body = search(&api, &carol, "q=secret").await;
    assert_eq!(body.status, StatusCode::OK);
    assert!(ids(&body.json).is_empty());
    assert!(
        ids(
            &search(&api, &carol, &format!("q=secret&conversation_id={dm}"))
                .await
                .json
        )
        .is_empty()
    );
    // Group hits carry the group name.
    let group_hit = search(
        &api,
        &alice,
        &format!("q=schedule&conversation_id={group_id}"),
    )
    .await;
    assert_eq!(group_hit.json["results"][0]["conversation_kind"], "group");
    assert_eq!(
        group_hit.json["results"][0]["conversation_name"],
        "Planning"
    );

    // Leaving the conversation removes access to its history.
    let me = call(&api, Method::GET, "/api/v1/auth/me", None, Some(&bob)).await;
    let bob_id = me.json["user"]["id"].as_str().unwrap().to_owned();
    sqlx::query("DELETE FROM conversation_members WHERE conversation_id=$1 AND user_id=$2")
        .bind(Uuid::parse_str(&group_id).unwrap())
        .bind(Uuid::parse_str(&bob_id).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(ids(&search(&api, &bob, "q=secret").await.json).len(), 1);

    // Search needs a session.
    let anonymous = call(
        &api,
        Method::GET,
        "/api/v1/search/messages?q=secret",
        None,
        None,
    )
    .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn blocked_senders_are_hidden_in_both_directions(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "blkalice").await;
    let bob = sign_in(&api, "blkbob").await;
    let carol = sign_in(&api, "blkcarol").await;
    let group = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["blkbob","blkcarol"]})),
        Some(&alice),
    )
    .await;
    let group_id = group.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    send(&api, &bob, &group_id, "report from bob").await;
    send(&api, &carol, &group_id, "report from carol").await;
    assert_eq!(ids(&search(&api, &alice, "q=report").await.json).len(), 2);

    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"blkcarol"})),
            Some(&alice)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    // The blocker no longer finds the blocked member's messages, and the blocked member loses the blocker's.
    assert_eq!(
        texts(&search(&api, &alice, "q=report").await.json),
        vec!["report from bob"]
    );
    send(&api, &alice, &group_id, "report from alice").await;
    let carols = search(&api, &carol, "q=report").await;
    assert!(
        !texts(&carols.json)
            .iter()
            .any(|text| text.contains("alice")),
        "{:?}",
        carols.json
    );
    assert_eq!(texts(&search(&api, &bob, "q=report").await.json).len(), 3);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn community_channels_respect_membership_and_read_permission(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let owner_reply = register(&api, "chowner").await;
    let member_reply = register(&api, "chmember").await;
    register(&api, "choutsider").await;
    assert_eq!(owner_reply.status, StatusCode::CREATED);
    assert_eq!(member_reply.status, StatusCode::CREATED);
    let owner = sign_in_existing(&api, "chowner").await;
    let member = sign_in_existing(&api, "chmember").await;
    let outsider = sign_in_existing(&api, "choutsider").await;
    let community = call(
        &api,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Search Club"})),
        Some(&owner),
    )
    .await;
    let community_id = community.json["community"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let invite = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{community_id}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":10})),
        Some(&owner),
    )
    .await;
    let joined = call(
        &api,
        Method::POST,
        "/api/v1/communities/join",
        Some(json!({"invite_code": invite.json["invite_code"]})),
        Some(&member),
    )
    .await;
    assert_eq!(joined.status, StatusCode::OK, "{:?}", joined.json);
    let channel = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{community_id}/channels"),
        Some(json!({"name":"general"})),
        Some(&owner),
    )
    .await;
    let conversation = channel.json["channel"]["conversation_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let channel_id = Uuid::parse_str(channel.json["channel"]["id"].as_str().unwrap()).unwrap();
    send(&api, &owner, &conversation, "roadmap review on friday").await;

    let hit = search(&api, &member, "q=roadmap").await;
    assert_eq!(hit.status, StatusCode::OK, "{:?}", hit.json);
    let channel_info = &hit.json["results"][0]["channel"];
    assert_eq!(channel_info["name"], "general");
    assert_eq!(channel_info["community_name"], "Search Club");
    assert_eq!(channel_info["community_id"], community_id);
    assert!(
        ids(&search(&api, &outsider, "q=roadmap").await.json).is_empty(),
        "non-members find nothing"
    );

    // Denying the default role view access on the channel hides its messages from members.
    sqlx::query("INSERT INTO channel_role_overrides(channel_id, role_id, allow_permissions, deny_permissions) SELECT $1, r.id, 0, 129 FROM community_roles r WHERE r.community_id=$2 AND r.position=0")
        .bind(channel_id)
        .bind(Uuid::parse_str(&community_id).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        ids(&search(&api, &member, "q=roadmap").await.json).is_empty(),
        "denied members find nothing"
    );
    // Search agrees with message history: whoever can no longer read the channel cannot search it.
    let history = call(
        &api,
        Method::GET,
        &format!("/api/v1/conversations/{conversation}/messages"),
        None,
        Some(&member),
    )
    .await;
    assert_eq!(history.status, StatusCode::NOT_FOUND);
}
