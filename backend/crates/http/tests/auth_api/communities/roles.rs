//! Stage 3: roles, role hierarchy and channel permission overrides.

use super::*;

/// The role Bobby holds, which lets them manage roles ranked below it.
struct Manager {
    bobby_id: String,
    role_id: String,
    role_uri: String,
    assign_uri: String,
}

pub(super) async fn roles_and_overrides(scene: &Scene, invites: &Invites) -> String {
    let manager = assign_manager_role(scene).await;
    manager_controls_only_lower_roles(scene).await;
    manager_cannot_touch_equal_rank(scene, invites, &manager).await;
    channel_overrides_and_cleanup(scene, &manager).await;
    manager.bobby_id
}

async fn assign_manager_role(scene: &Scene) -> Manager {
    let app = &scene.app;
    let alice = scene.alice.as_str();
    let bobby = scene.bobby.as_str();
    let community_id = scene.community_id.as_str();

    let role_uri = format!("/api/v1/communities/{community_id}/roles");
    let role = send(
        app,
        Call {
            method: Method::POST,
            uri: &role_uri,
            body: Some(json!({"name":"restricted", "permissions":28})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(role.status, StatusCode::CREATED, "{:?}", role.json);
    let role_id = role.json["role"]["id"].as_str().unwrap();
    let role_uri = format!("{role_uri}/{role_id}");
    let role_update = send(
        app,
        Call {
            method: Method::PATCH,
            uri: &role_uri,
            body: Some(json!({"name":"moderators","permissions":28,"position":1})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(role_update.status, StatusCode::OK, "{:?}", role_update.json);
    assert_eq!(role_update.json["role"]["name"], "moderators");
    let bobby_profile = get(app, "/api/v1/auth/me", Some(bobby)).await;
    let bobby_id = bobby_profile.json["user"]["id"].as_str().unwrap();
    let assign_uri =
        format!("/api/v1/communities/{community_id}/members/{bobby_id}/roles/{role_id}");
    assert_eq!(
        send(
            app,
            Call {
                method: Method::POST,
                uri: &assign_uri,
                body: None,
                cookie: Some(alice),
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let alice_id = get(app, "/api/v1/auth/me", Some(alice)).await.json["user"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        send(
            app,
            Call {
                method: Method::POST,
                uri: &format!(
                    "/api/v1/communities/{community_id}/members/{alice_id}/roles/{role_id}"
                ),
                body: None,
                cookie: Some(alice),
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let owner_role_update = send(
        app,
        Call {
            method: Method::PATCH,
            uri: &role_uri,
            body: Some(json!({"name":"moderators","permissions":28,"position":1})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(owner_role_update.status, StatusCode::OK);

    Manager {
        bobby_id: bobby_id.to_owned(),
        role_id: role_id.to_owned(),
        role_uri,
        assign_uri,
    }
}

async fn manager_controls_only_lower_roles(scene: &Scene) {
    let app = &scene.app;
    let alice = scene.alice.as_str();
    let bobby = scene.bobby.as_str();
    let community_id = scene.community_id.as_str();

    let subordinate = send(
        app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/communities/{community_id}/roles"),
            body: Some(json!({"name":"helpers", "permissions":1})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let subordinate_id = subordinate.json["role"]["id"].as_str().unwrap();
    let move_above_manager = send(
        app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}/roles/{subordinate_id}"),
            body: Some(json!({"name":"helpers", "permissions":1, "position":1})),
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(move_above_manager.status, StatusCode::NOT_FOUND);
    let lower_role = send(
        app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/communities/{community_id}/roles"),
            body: Some(json!({"name":"newbies", "permissions":1})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let lower_role_id = lower_role.json["role"]["id"].as_str().unwrap();
    let escalate_permissions = send(
        app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}/roles/{lower_role_id}"),
            body: Some(json!({"name":"newbies", "permissions":32, "position":3})),
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(escalate_permissions.status, StatusCode::NOT_FOUND);
    let manage_lower_role = send(
        app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}/roles/{lower_role_id}"),
            body: Some(json!({"name":"newbies-updated", "permissions":1, "position":3})),
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(manage_lower_role.status, StatusCode::OK);
    let delete_lower_role = send(
        app,
        Call {
            method: Method::DELETE,
            uri: &format!("/api/v1/communities/{community_id}/roles/{lower_role_id}"),
            body: None,
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(delete_lower_role.status, StatusCode::NO_CONTENT);
}

async fn manager_cannot_touch_equal_rank(scene: &Scene, invites: &Invites, manager: &Manager) {
    let app = &scene.app;
    let bobby = scene.bobby.as_str();
    let community_id = scene.community_id.as_str();
    let carol_id = invites.carol_id.as_str();
    let bobby_id = manager.bobby_id.as_str();
    let role_id = manager.role_id.as_str();
    let role_uri = manager.role_uri.as_str();

    let assign_equal_rank = send(
        app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/communities/{community_id}/members/{carol_id}/roles/{role_id}"),
            body: None,
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(assign_equal_rank.status, StatusCode::NOT_FOUND);
    let remove_equal_rank = send(
        app,
        Call {
            method: Method::DELETE,
            uri: &format!("/api/v1/communities/{community_id}/members/{bobby_id}/roles/{role_id}"),
            body: None,
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(remove_equal_rank.status, StatusCode::NOT_FOUND);
    let delete_equal_rank = send(
        app,
        Call {
            method: Method::DELETE,
            uri: role_uri,
            body: None,
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(delete_equal_rank.status, StatusCode::NOT_FOUND);
}

async fn channel_overrides_and_cleanup(scene: &Scene, manager: &Manager) {
    let Scene {
        app,
        second_channel,
        second_channel_uri,
        ..
    } = scene;
    let alice = scene.alice.as_str();
    let bobby = scene.bobby.as_str();
    let channel_id = scene.channel_id.as_str();
    let conversation_id = scene.conversation_id.as_str();
    let role_id = manager.role_id.as_str();
    let role_uri = manager.role_uri.as_str();
    let assign_uri = manager.assign_uri.as_str();

    let override_uri = format!("/api/v1/channels/{channel_id}/permissions/{role_id}");
    let conflicting_override = send(
        app,
        Call {
            method: Method::PUT,
            uri: &override_uri,
            body: Some(json!({"allow":64,"deny":64})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(
        conflicting_override.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        send(
            app,
            Call {
                method: Method::PUT,
                uri: &override_uri,
                body: Some(json!({"allow":0,"deny":64})),
                cookie: Some(alice),
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let denied_send = send(
        app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{conversation_id}/messages"),
            body: Some(json!({"client_message_id":Uuid::now_v7(), "content":"not permitted"})),
            cookie: Some(bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(denied_send.status, StatusCode::NOT_FOUND);
    assert_eq!(
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: assign_uri,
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
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: role_uri,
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
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: second_channel_uri,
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
        get(
            app,
            &format!(
                "/api/v1/conversations/{}",
                second_channel.json["channel"]["conversation_id"]
                    .as_str()
                    .unwrap()
            ),
            Some(alice)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
}
