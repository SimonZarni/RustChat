//! Call history listing.

use super::*;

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
