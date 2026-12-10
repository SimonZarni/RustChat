//! Stages 1 and 2: categories and channels, then invites and membership.

use super::*;

#[expect(clippy::too_many_lines, reason = "predates the limit")]
pub(super) async fn channels_and_categories(pool: PgPool) -> Scene {
    let app = app(pool.clone());
    for username in ["alice", "bobby", "carol"] {
        register(&app, username).await;
    }
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let carol = login_cookie(&app, "carol").await;

    let created = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities",
            body: Some(json!({"name":"Rustaceans", "description":"A place to build"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json);
    assert!(created.json["community"]["created_at"].is_string());
    let community_id = created.json["community"]["id"].as_str().unwrap();
    let categories_uri = format!("/api/v1/communities/{community_id}/categories");
    let category = send(
        &app,
        Call {
            method: Method::POST,
            uri: &categories_uri,
            body: Some(json!({"name":"Projects"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(category.status, StatusCode::CREATED, "{:?}", category.json);
    let category_id = category.json["category"]["id"].as_str().unwrap();
    let second_category = send(
        &app,
        Call {
            method: Method::POST,
            uri: &categories_uri,
            body: Some(json!({"name":"General"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(second_category.status, StatusCode::CREATED);
    let second_category_id = second_category.json["category"]["id"].as_str().unwrap();
    let category_update = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &format!("{categories_uri}/{second_category_id}"),
            body: Some(json!({"name":"Lobby","position":0})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(
        category_update.status,
        StatusCode::OK,
        "{:?}",
        category_update.json
    );
    assert_eq!(category_update.json["category"]["name"], "Lobby");
    let listed_categories = get(&app, &categories_uri, Some(&alice)).await;
    assert_eq!(listed_categories.json["categories"][0]["name"], "Lobby");
    let hidden_categories = get(&app, &categories_uri, Some(&carol)).await;
    assert_eq!(hidden_categories.status, StatusCode::NOT_FOUND);
    let channels_uri = format!("/api/v1/communities/{community_id}/channels");
    let channel = send(
        &app,
        Call {
            method: Method::POST,
            uri: &channels_uri,
            body: Some(json!({"name":"general", "description":"Open discussion", "category_id":category_id})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(channel.status, StatusCode::CREATED, "{:?}", channel.json);
    assert!(channel.json["channel"]["created_at"].is_string());
    assert_eq!(channel.json["channel"]["category_id"], category_id);
    let channel_id = channel.json["channel"]["id"].as_str().unwrap();
    let channel_uri = format!("{channels_uri}/{channel_id}");
    let moved_channel = send(&app, Call {
        method: Method::PATCH,
        uri: &channel_uri,
        body: Some(json!({"name":"general","description":"Open discussion","read_only":false,"position":0,"category_id":second_category_id})),
        cookie: Some(&alice),
        origin: Some(ORIGIN),
    }).await;
    assert_eq!(
        moved_channel.status,
        StatusCode::OK,
        "{:?}",
        moved_channel.json
    );
    assert_eq!(
        moved_channel.json["channel"]["category_id"],
        second_category_id
    );
    let unchanged_category = send(&app, Call {
        method: Method::PATCH,
        uri: &channel_uri,
        body: Some(json!({"name":"general","description":"Open discussion","read_only":false,"position":0})),
        cookie: Some(&alice),
        origin: Some(ORIGIN),
    }).await;
    assert_eq!(
        unchanged_category.json["channel"]["category_id"],
        second_category_id
    );
    let deleted_category = send(
        &app,
        Call {
            method: Method::DELETE,
            uri: &format!("{categories_uri}/{second_category_id}"),
            body: None,
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(deleted_category.status, StatusCode::NO_CONTENT);
    let refreshed_channels = get(&app, &channels_uri, Some(&alice)).await;
    assert_eq!(
        refreshed_channels.json["channels"][0]["category_id"],
        serde_json::Value::Null
    );
    let conversation_id = channel.json["channel"]["conversation_id"].as_str().unwrap();
    let second_channel = send(
        &app,
        Call {
            method: Method::POST,
            uri: &channels_uri,
            body: Some(json!({"name":"announcements"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(second_channel.status, StatusCode::CREATED);
    let second_channel_id = second_channel.json["channel"]["id"].as_str().unwrap();
    let second_channel_uri =
        format!("/api/v1/communities/{community_id}/channels/{second_channel_id}");
    let channel_update = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &second_channel_uri,
            body: Some(
                json!({"name":"news","description":"Updates","read_only":false,"position":0}),
            ),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(
        channel_update.status,
        StatusCode::OK,
        "{:?}",
        channel_update.json
    );
    assert_eq!(channel_update.json["channel"]["name"], "news");
    assert_eq!(channel_update.json["channel"]["position"], 0);
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &second_channel_uri,
                body: None,
                cookie: Some(&bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, &channels_uri, Some(&bobby)).await.status,
        StatusCode::NOT_FOUND
    );

    Scene {
        community_id: community_id.to_owned(),
        channel_id: channel_id.to_owned(),
        conversation_id: conversation_id.to_owned(),
        channels_uri,
        second_channel,
        second_channel_uri,
        app,
        pool,
        alice,
        bobby,
        carol,
    }
}

#[expect(clippy::too_many_lines, reason = "predates the limit")]
pub(super) async fn invites_and_membership(scene: &Scene) -> Invites {
    let app = &scene.app;
    let alice = scene.alice.as_str();
    let bobby = scene.bobby.as_str();
    let carol = scene.carol.as_str();
    let community_id = scene.community_id.as_str();
    let channels_uri = scene.channels_uri.as_str();

    let invite_uri = format!("/api/v1/communities/{community_id}/invites");
    let invite = send(
        app,
        Call {
            method: Method::POST,
            uri: &invite_uri,
            body: Some(json!({"max_uses":1, "ttl_seconds":600})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(invite.status, StatusCode::CREATED, "{:?}", invite.json);
    let listed_invites = get(app, &invite_uri, Some(alice)).await;
    assert_eq!(
        listed_invites.status,
        StatusCode::OK,
        "{:?}",
        listed_invites.json
    );
    assert_eq!(listed_invites.json["invites"].as_array().unwrap().len(), 1);
    assert!(listed_invites.json["invites"][0].get("id").is_some());
    assert!(
        listed_invites.json["invites"][0]
            .get("invite_code")
            .is_none()
    );
    assert_eq!(
        get(app, &invite_uri, Some(carol)).await.status,
        StatusCode::NOT_FOUND
    );
    let joined = send(
        app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities/join",
            body: Some(json!({"invite_code":invite.json["invite_code"]})),
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(joined.status, StatusCode::OK, "{:?}", joined.json);
    assert_eq!(
        get(app, channels_uri, Some(bobby)).await.status,
        StatusCode::OK
    );
    let carol_invite = send(
        app,
        Call {
            method: Method::POST,
            uri: &invite_uri,
            body: Some(json!({})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(carol_invite.status, StatusCode::CREATED);
    assert_eq!(
        send(
            app,
            Call {
                method: Method::POST,
                uri: "/api/v1/communities/join",
                body: Some(json!({"invite_code":carol_invite.json["invite_code"]})),
                cookie: Some(carol),
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::OK
    );
    let carol_id = get(app, "/api/v1/auth/me", Some(carol)).await.json["user"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let carol_membership_uri = format!("/api/v1/communities/{community_id}/members/{carol_id}");
    assert_eq!(
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: &carol_membership_uri,
                body: None,
                cookie: Some(bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: &carol_membership_uri,
                body: None,
                cookie: Some(alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get(app, channels_uri, Some(carol)).await.status,
        StatusCode::NOT_FOUND
    );
    let remaining_members = get(
        app,
        &format!("/api/v1/communities/{community_id}/members"),
        Some(alice),
    )
    .await;
    assert!(
        !remaining_members.json["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|member| member["id"] == carol_id)
    );
    let invite_reuse = send(
        app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities/join",
            body: Some(json!({"invite_code":invite.json["invite_code"]})),
            cookie: Some(carol),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(invite_reuse.status, StatusCode::NOT_FOUND);

    Invites {
        carol_id: carol_id.to_owned(),
        invite_uri,
    }
}
