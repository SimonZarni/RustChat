//! Stage 4: invite revocation, leaving, ownership transfer and deletion.

use super::*;

#[expect(clippy::too_many_lines, reason = "predates the limit")]
pub(super) async fn invites_ownership_and_deletion(
    scene: &Scene,
    invites: &Invites,
    bobby_id: &str,
) {
    let Scene { app, .. } = scene;
    let pool = scene.pool.clone();
    let alice = scene.alice.as_str();
    let bobby = scene.bobby.as_str();
    let carol = scene.carol.as_str();
    let community_id = scene.community_id.as_str();
    let channels_uri = scene.channels_uri.as_str();
    let invite_uri = invites.invite_uri.as_str();

    let revoked_invite = send(
        app,
        Call {
            method: Method::POST,
            uri: invite_uri,
            body: Some(json!({"ttl_seconds":600})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(revoked_invite.status, StatusCode::CREATED);
    let revoke_body = Some(json!({"invite_code":revoked_invite.json["invite_code"]}));
    assert_eq!(
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: invite_uri,
                body: revoke_body.clone(),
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
                uri: invite_uri,
                body: revoke_body,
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
                method: Method::POST,
                uri: "/api/v1/communities/join",
                body: Some(json!({"invite_code":revoked_invite.json["invite_code"]})),
                cookie: Some(carol),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let _active_invite = send(
        app,
        Call {
            method: Method::POST,
            uri: invite_uri,
            body: Some(json!({})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(_active_invite.status, StatusCode::CREATED);
    let listed_invite = get(app, invite_uri, Some(alice)).await;
    let listed_invite_id = listed_invite.json["invites"][0]["id"].as_str().unwrap();
    let revoke_by_id_uri = format!("{invite_uri}/{listed_invite_id}");
    assert_eq!(
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: &revoke_by_id_uri,
                body: None,
                cookie: Some(alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let updated_invites = get(app, invite_uri, Some(alice)).await;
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
            app,
            Call {
                method: Method::DELETE,
                uri: &leave_uri,
                body: None,
                cookie: Some(alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: &leave_uri,
                body: None,
                cookie: Some(bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get(app, channels_uri, Some(bobby)).await.status,
        StatusCode::NOT_FOUND
    );
    let transfer_invite = send(
        app,
        Call {
            method: Method::POST,
            uri: invite_uri,
            body: Some(json!({})),
            cookie: Some(alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(transfer_invite.status, StatusCode::CREATED);
    assert_eq!(
        send(
            app,
            Call {
                method: Method::POST,
                uri: "/api/v1/communities/join",
                body: Some(json!({"invite_code":transfer_invite.json["invite_code"]})),
                cookie: Some(bobby),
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
            app,
            Call {
                method: Method::POST,
                uri: &transfer_uri,
                body: Some(json!({"new_owner_id":bobby_id,"confirm":true})),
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
                method: Method::PATCH,
                uri: &format!("/api/v1/communities/{community_id}"),
                body: Some(json!({"name":"No longer owner","description":""})),
                cookie: Some(alice),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let settings = send(
        app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}"),
            body: Some(json!({"name":"RustChat","description":"Updated by new owner"})),
            cookie: Some(bobby),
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
            app,
            Call {
                method: Method::DELETE,
                uri: &community_uri,
                body: Some(json!({"confirm":false})),
                cookie: Some(bobby),
                origin: Some(ORIGIN)
            }
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        send(
            app,
            Call {
                method: Method::DELETE,
                uri: &community_uri,
                body: Some(json!({"confirm":true})),
                cookie: Some(bobby),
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
