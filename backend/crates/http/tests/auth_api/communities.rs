//! Community invites, channels and roles.

use axum::http::{Method, StatusCode};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::harness::{Call, ORIGIN, app, get, login_cookie, register, send};
#[sqlx::test(migrator = "MIGRATOR")]
async fn community_invites_channels_and_roles_enforce_membership_permissions(pool: PgPool) {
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

    let invite_uri = format!("/api/v1/communities/{community_id}/invites");
    let invite = send(
        &app,
        Call {
            method: Method::POST,
            uri: &invite_uri,
            body: Some(json!({"max_uses":1, "ttl_seconds":600})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(invite.status, StatusCode::CREATED, "{:?}", invite.json);
    let listed_invites = get(&app, &invite_uri, Some(&alice)).await;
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
        get(&app, &invite_uri, Some(&carol)).await.status,
        StatusCode::NOT_FOUND
    );
    let joined = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities/join",
            body: Some(json!({"invite_code":invite.json["invite_code"]})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(joined.status, StatusCode::OK, "{:?}", joined.json);
    assert_eq!(
        get(&app, &channels_uri, Some(&bobby)).await.status,
        StatusCode::OK
    );
    let carol_invite = send(
        &app,
        Call {
            method: Method::POST,
            uri: &invite_uri,
            body: Some(json!({})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(carol_invite.status, StatusCode::CREATED);
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::POST,
                uri: "/api/v1/communities/join",
                body: Some(json!({"invite_code":carol_invite.json["invite_code"]})),
                cookie: Some(&carol),
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::OK
    );
    let carol_id = get(&app, "/api/v1/auth/me", Some(&carol)).await.json["user"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let carol_membership_uri = format!("/api/v1/communities/{community_id}/members/{carol_id}");
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &carol_membership_uri,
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
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &carol_membership_uri,
                body: None,
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get(&app, &channels_uri, Some(&carol)).await.status,
        StatusCode::NOT_FOUND
    );
    let remaining_members = get(
        &app,
        &format!("/api/v1/communities/{community_id}/members"),
        Some(&alice),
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
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities/join",
            body: Some(json!({"invite_code":invite.json["invite_code"]})),
            cookie: Some(&carol),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(invite_reuse.status, StatusCode::NOT_FOUND);

    let role_uri = format!("/api/v1/communities/{community_id}/roles");
    let role = send(
        &app,
        Call {
            method: Method::POST,
            uri: &role_uri,
            body: Some(json!({"name":"restricted", "permissions":28})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(role.status, StatusCode::CREATED, "{:?}", role.json);
    let role_id = role.json["role"]["id"].as_str().unwrap();
    let role_uri = format!("{role_uri}/{role_id}");
    let role_update = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &role_uri,
            body: Some(json!({"name":"moderators","permissions":28,"position":1})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(role_update.status, StatusCode::OK, "{:?}", role_update.json);
    assert_eq!(role_update.json["role"]["name"], "moderators");
    let bobby_profile = get(&app, "/api/v1/auth/me", Some(&bobby)).await;
    let bobby_id = bobby_profile.json["user"]["id"].as_str().unwrap();
    let assign_uri =
        format!("/api/v1/communities/{community_id}/members/{bobby_id}/roles/{role_id}");
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::POST,
                uri: &assign_uri,
                body: None,
                cookie: Some(&alice),
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let alice_id = get(&app, "/api/v1/auth/me", Some(&alice)).await.json["user"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::POST,
                uri: &format!(
                    "/api/v1/communities/{community_id}/members/{alice_id}/roles/{role_id}"
                ),
                body: None,
                cookie: Some(&alice),
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let owner_role_update = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &role_uri,
            body: Some(json!({"name":"moderators","permissions":28,"position":1})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(owner_role_update.status, StatusCode::OK);
    let subordinate = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/communities/{community_id}/roles"),
            body: Some(json!({"name":"helpers", "permissions":1})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let subordinate_id = subordinate.json["role"]["id"].as_str().unwrap();
    let move_above_manager = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}/roles/{subordinate_id}"),
            body: Some(json!({"name":"helpers", "permissions":1, "position":1})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(move_above_manager.status, StatusCode::NOT_FOUND);
    let lower_role = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/communities/{community_id}/roles"),
            body: Some(json!({"name":"newbies", "permissions":1})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let lower_role_id = lower_role.json["role"]["id"].as_str().unwrap();
    let escalate_permissions = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}/roles/{lower_role_id}"),
            body: Some(json!({"name":"newbies", "permissions":32, "position":3})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(escalate_permissions.status, StatusCode::NOT_FOUND);
    let manage_lower_role = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}/roles/{lower_role_id}"),
            body: Some(json!({"name":"newbies-updated", "permissions":1, "position":3})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(manage_lower_role.status, StatusCode::OK);
    let delete_lower_role = send(
        &app,
        Call {
            method: Method::DELETE,
            uri: &format!("/api/v1/communities/{community_id}/roles/{lower_role_id}"),
            body: None,
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(delete_lower_role.status, StatusCode::NO_CONTENT);
    let assign_equal_rank = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/communities/{community_id}/members/{carol_id}/roles/{role_id}"),
            body: None,
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(assign_equal_rank.status, StatusCode::NOT_FOUND);
    let remove_equal_rank = send(
        &app,
        Call {
            method: Method::DELETE,
            uri: &format!("/api/v1/communities/{community_id}/members/{bobby_id}/roles/{role_id}"),
            body: None,
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(remove_equal_rank.status, StatusCode::NOT_FOUND);
    let delete_equal_rank = send(
        &app,
        Call {
            method: Method::DELETE,
            uri: &role_uri,
            body: None,
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(delete_equal_rank.status, StatusCode::NOT_FOUND);
    let override_uri = format!("/api/v1/channels/{channel_id}/permissions/{role_id}");
    let conflicting_override = send(
        &app,
        Call {
            method: Method::PUT,
            uri: &override_uri,
            body: Some(json!({"allow":64,"deny":64})),
            cookie: Some(&alice),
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
            &app,
            Call {
                method: Method::PUT,
                uri: &override_uri,
                body: Some(json!({"allow":0,"deny":64})),
                cookie: Some(&alice),
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let denied_send = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{conversation_id}/messages"),
            body: Some(json!({"client_message_id":Uuid::now_v7(), "content":"not permitted"})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(denied_send.status, StatusCode::NOT_FOUND);
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &assign_uri,
                body: None,
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &role_uri,
                body: None,
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &second_channel_uri,
                body: None,
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get(
            &app,
            &format!(
                "/api/v1/conversations/{}",
                second_channel.json["channel"]["conversation_id"]
                    .as_str()
                    .unwrap()
            ),
            Some(&alice)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    let revoked_invite = send(
        &app,
        Call {
            method: Method::POST,
            uri: &invite_uri,
            body: Some(json!({"ttl_seconds":600})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(revoked_invite.status, StatusCode::CREATED);
    let revoke_body = Some(json!({"invite_code":revoked_invite.json["invite_code"]}));
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &invite_uri,
                body: revoke_body.clone(),
                cookie: Some(&bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &invite_uri,
                body: revoke_body,
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::POST,
                uri: "/api/v1/communities/join",
                body: Some(json!({"invite_code":revoked_invite.json["invite_code"]})),
                cookie: Some(&carol),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let _active_invite = send(
        &app,
        Call {
            method: Method::POST,
            uri: &invite_uri,
            body: Some(json!({})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(_active_invite.status, StatusCode::CREATED);
    let listed_invite = get(&app, &invite_uri, Some(&alice)).await;
    let listed_invite_id = listed_invite.json["invites"][0]["id"].as_str().unwrap();
    let revoke_by_id_uri = format!("{invite_uri}/{listed_invite_id}");
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &revoke_by_id_uri,
                body: None,
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let updated_invites = get(&app, &invite_uri, Some(&alice)).await;
    assert!(
        updated_invites.json["invites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|invite| invite["id"] == listed_invite_id && !invite["revoked_at"].is_null())
    );
    let leave_uri = format!("/api/v1/communities/{community_id}/members");
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &leave_uri,
                body: None,
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &leave_uri,
                body: None,
                cookie: Some(&bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get(&app, &channels_uri, Some(&bobby)).await.status,
        StatusCode::NOT_FOUND
    );
    let transfer_invite = send(
        &app,
        Call {
            method: Method::POST,
            uri: &invite_uri,
            body: Some(json!({})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(transfer_invite.status, StatusCode::CREATED);
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::POST,
                uri: "/api/v1/communities/join",
                body: Some(json!({"invite_code":transfer_invite.json["invite_code"]})),
                cookie: Some(&bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::OK
    );
    let transfer_uri = format!("/api/v1/communities/{community_id}/ownership");
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::POST,
                uri: &transfer_uri,
                body: Some(json!({"new_owner_id":bobby_id,"confirm":true})),
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::PATCH,
                uri: &format!("/api/v1/communities/{community_id}"),
                body: Some(json!({"name":"No longer owner","description":""})),
                cookie: Some(&alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let settings = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}"),
            body: Some(json!({"name":"RustChat","description":"Updated by new owner"})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(settings.status, StatusCode::OK, "{:?}", settings.json);
    let audit_before_delete: i64 = sqlx::query_scalar("SELECT count(*) FROM community_audit_log WHERE community_id=$1 AND event_type IN ('ownership.transferred','settings.updated')").bind(Uuid::parse_str(community_id).unwrap()).fetch_one(&pool).await.unwrap();
    assert_eq!(audit_before_delete, 2);
    let community_uri = format!("/api/v1/communities/{community_id}");
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &community_uri,
                body: Some(json!({"confirm":false})),
                cookie: Some(&bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::DELETE,
                uri: &community_uri,
                body: Some(json!({"confirm":true})),
                cookie: Some(&bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let deletion_audit: i64 = sqlx::query_scalar("SELECT count(*) FROM community_audit_log WHERE community_id IS NULL AND event_type='community.deleted'").fetch_one(&pool).await.unwrap();
    assert_eq!(deletion_audit, 1);
}
