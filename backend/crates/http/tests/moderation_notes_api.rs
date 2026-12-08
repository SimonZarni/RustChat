//! Moderator notes, history filters and the moderation member search.
mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

fn id_of(response: &serde_json::Value) -> Uuid {
    Uuid::parse_str(response["user"]["id"].as_str().unwrap()).unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn notes_are_private_idempotent_audited_and_bounded(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let owner = id_of(&register(&app, "noteowner").await.json);
    let member = id_of(&register(&app, "notemember").await.json);
    let moderator = id_of(&register(&app, "notemod").await.json);
    let stranger = id_of(&register(&app, "notestranger").await.json);
    let owner_cookie = sign_in_existing(&app, "noteowner").await;
    let member_cookie = sign_in_existing(&app, "notemember").await;
    let mod_cookie = sign_in_existing(&app, "notemod").await;
    let stranger_cookie = sign_in_existing(&app, "notestranger").await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Notes"})),
        Some(&owner_cookie),
    )
    .await;
    let community = Uuid::parse_str(created.json["community"]["id"].as_str().unwrap()).unwrap();
    for user in [member, moderator] {
        sqlx::query(
            "INSERT INTO community_members(community_id,user_id,joined_at) VALUES($1,$2,now())",
        )
        .bind(community)
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    }
    let base = format!("/api/v1/communities/{community}/members/{member}/notes");
    let note = Uuid::now_v7();
    let path = format!("{base}/{note}");
    let body = json!({"body":"  Warned about links.  "});

    // Without manage-members nothing is visible, including to the subject.
    for cookie in [&member_cookie, &mod_cookie, &stranger_cookie] {
        let read = call(&app, Method::GET, &base, None, Some(cookie)).await;
        assert_eq!(read.status, StatusCode::NOT_FOUND);
        let write = call(&app, Method::PUT, &path, Some(body.clone()), Some(cookie)).await;
        assert_eq!(write.status, StatusCode::NOT_FOUND);
    }
    assert_eq!(
        call(&app, Method::GET, &base, None, None).await.status,
        StatusCode::UNAUTHORIZED
    );

    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO community_roles(id,community_id,name,permissions,position,is_default) VALUES($1,$2,'Mods',16,1,false)")
        .bind(role).bind(community).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO community_member_roles(community_id,user_id,role_id) VALUES($1,$2,$3)",
    )
    .bind(community)
    .bind(moderator)
    .bind(role)
    .execute(&pool)
    .await
    .unwrap();

    for _ in 0..2 {
        let write = call(
            &app,
            Method::PUT,
            &path,
            Some(body.clone()),
            Some(&mod_cookie),
        )
        .await;
        assert_eq!(write.status, StatusCode::NO_CONTENT, "{:?}", write.json);
    }
    let changed = call(
        &app,
        Method::PUT,
        &path,
        Some(json!({"body":"Different"})),
        Some(&mod_cookie),
    )
    .await;
    assert_eq!(changed.status, StatusCode::CONFLICT);
    for invalid in ["   ".to_owned(), "x".repeat(2001), "a\u{0}b".to_owned()] {
        let rejected = call(
            &app,
            Method::PUT,
            &format!("{base}/{}", Uuid::now_v7()),
            Some(json!({"body":invalid})),
            Some(&mod_cookie),
        )
        .await;
        assert!(rejected.status.is_client_error(), "{}", rejected.status);
    }
    // Nobody can write about themselves or about someone unknown to the community.
    for subject in [moderator, stranger] {
        let rejected = call(
            &app,
            Method::PUT,
            &format!(
                "/api/v1/communities/{community}/members/{subject}/notes/{}",
                Uuid::now_v7()
            ),
            Some(body.clone()),
            Some(&mod_cookie),
        )
        .await;
        assert_eq!(rejected.status, StatusCode::NOT_FOUND);
    }

    let listed = call(&app, Method::GET, &base, None, Some(&owner_cookie)).await;
    assert_eq!(listed.json["notes"].as_array().unwrap().len(), 1);
    assert_eq!(listed.json["notes"][0]["body"], "Warned about links.");
    assert_eq!(listed.json["notes"][0]["author_username"], "notemod");
    assert_eq!(listed.json["notes"][0]["can_delete"], true);

    // A moderator cannot delete someone else's note; the owner can.
    let owners = Uuid::now_v7();
    let write = call(
        &app,
        Method::PUT,
        &format!("{base}/{owners}"),
        Some(json!({"body":"Owner note"})),
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(write.status, StatusCode::NO_CONTENT);
    let first = call(
        &app,
        Method::GET,
        &format!("{base}?limit=1"),
        None,
        Some(&mod_cookie),
    )
    .await;
    assert_eq!(first.json["notes"][0]["body"], "Owner note");
    assert_eq!(first.json["notes"][0]["can_delete"], false);
    let cursor = first.json["next_cursor"].as_str().unwrap();
    let second = call(
        &app,
        Method::GET,
        &format!("{base}?limit=1&before={cursor}"),
        None,
        Some(&mod_cookie),
    )
    .await;
    assert_eq!(second.json["notes"][0]["body"], "Warned about links.");
    assert!(second.json["next_cursor"].is_null());
    let refused = call(
        &app,
        Method::DELETE,
        &format!("{base}/{owners}"),
        None,
        Some(&mod_cookie),
    )
    .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    let removed = call(&app, Method::DELETE, &path, None, Some(&owner_cookie)).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);

    let audited: Vec<(String, String)> = sqlx::query_as(
        "SELECT event_type, details::text FROM community_audit_log WHERE event_type LIKE 'member.note%' ORDER BY created_at",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audited.len(), 3);
    assert!(
        audited
            .iter()
            .all(|(_, details)| !details.contains("links"))
    );

    sqlx::query("INSERT INTO community_member_notes(id,community_id,subject_id,author_id,body) SELECT gen_random_uuid(),$1,$2,$3,'filler' FROM generate_series(1,99)")
        .bind(community).bind(member).bind(owner).execute(&pool).await.unwrap();
    let full = call(
        &app,
        Method::PUT,
        &format!("{base}/{}", Uuid::now_v7()),
        Some(body.clone()),
        Some(&mod_cookie),
    )
    .await;
    assert_eq!(full.status, StatusCode::CONFLICT);
    assert_eq!(full.json["error"]["code"], "NOTE_LIMIT", "{:?}", full.json);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn former_members_stay_findable_and_history_filters_apply(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let owner = id_of(&register(&app, "findowner").await.json);
    let banned = id_of(&register(&app, "find_banned").await.json);
    let removed = id_of(&register(&app, "findremoved").await.json);
    register(&app, "findunrelated").await;
    let owner_cookie = sign_in_existing(&app, "findowner").await;
    let outsider_cookie = sign_in_existing(&app, "findunrelated").await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Find"})),
        Some(&owner_cookie),
    )
    .await;
    let community = Uuid::parse_str(created.json["community"]["id"].as_str().unwrap()).unwrap();
    sqlx::query("INSERT INTO community_bans(community_id,user_id,created_by,created_at,target_rank) VALUES($1,$2,$3,now(),2147483647)")
        .bind(community).bind(banned).bind(owner).execute(&pool).await.unwrap();
    for (event, key, subject, at) in [
        ("member.banned", "user_id", banned, "2026-01-10T00:00:00Z"),
        (
            "member.timed_out",
            "user_id",
            banned,
            "2026-02-10T00:00:00Z",
        ),
        (
            "member.removed",
            "removed_user_id",
            removed,
            "2026-03-10T00:00:00Z",
        ),
    ] {
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES(gen_random_uuid(),$1,$2,$3,jsonb_build_object($4::text,$5::uuid),$6::timestamptz)")
            .bind(community).bind(owner).bind(event).bind(key).bind(subject).bind(at)
            .execute(&pool).await.unwrap();
    }

    let search = format!("/api/v1/communities/{community}/moderation/members");
    assert_eq!(
        call(&app, Method::GET, &search, None, Some(&outsider_cookie))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let all = call(&app, Method::GET, &search, None, Some(&owner_cookie)).await;
    assert_eq!(all.status, StatusCode::OK, "{:?}", all.json);
    let found: Vec<_> = all.json["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["username"].as_str().unwrap(),
                m["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("find_banned", "banned"),
            ("findowner", "member"),
            ("findremoved", "former")
        ]
    );
    // LIKE wildcards in the search are literal.
    let literal = call(
        &app,
        Method::GET,
        &format!("{search}?q=d_b"),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(literal.json["members"].as_array().unwrap().len(), 1);
    let first = call(
        &app,
        Method::GET,
        &format!("{search}?limit=2"),
        None,
        Some(&owner_cookie),
    )
    .await;
    let cursor = &first.json["next_cursor"];
    let rest = call(
        &app,
        Method::GET,
        &format!(
            "{search}?limit=2&after_username={}&after_id={}",
            cursor["username"].as_str().unwrap(),
            cursor["id"].as_str().unwrap()
        ),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(rest.json["members"][0]["username"], "findremoved");

    // A former member with a record can still be annotated.
    let write = call(
        &app,
        Method::PUT,
        &format!(
            "/api/v1/communities/{community}/members/{removed}/notes/{}",
            Uuid::now_v7()
        ),
        Some(json!({"body":"Left after a warning"})),
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(write.status, StatusCode::NO_CONTENT, "{:?}", write.json);

    let history = format!("/api/v1/communities/{community}/members/{banned}/moderation-history");
    let types = |value: &serde_json::Value| {
        value["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["event_type"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    for (query, expected) in [
        ("", vec!["member.timed_out", "member.banned"]),
        ("?category=bans", vec!["member.banned"]),
        ("?category=spam", vec![]),
        ("?since=2026-02-10T00:00:00Z", vec!["member.timed_out"]),
        ("?until=2026-02-10T00:00:00Z", vec!["member.banned"]),
    ] {
        let page = call(
            &app,
            Method::GET,
            &format!("{history}{query}"),
            None,
            Some(&owner_cookie),
        )
        .await;
        assert_eq!(page.status, StatusCode::OK, "{query} {:?}", page.json);
        assert_eq!(types(&page.json), expected, "{query}");
    }
    let page = call(&app, Method::GET, &history, None, Some(&owner_cookie)).await;
    assert_eq!(page.json["entries"][0]["actor_username"], "findowner");
    for query in [
        "?category=everything",
        "?since=yesterday",
        "?since=2026-02-01T00:00:00Z&until=2026-01-01T00:00:00Z",
    ] {
        let page = call(
            &app,
            Method::GET,
            &format!("{history}{query}"),
            None,
            Some(&owner_cookie),
        )
        .await;
        assert!(page.status.is_client_error(), "{query}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn repeat_offender_summary_counts_offences_in_the_period(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let owner = id_of(&register(&app, "sumowner").await.json);
    let noisy = id_of(&register(&app, "sumnoisy").await.json);
    let reported = id_of(&register(&app, "sumreported").await.json);
    let quiet = id_of(&register(&app, "sumquiet").await.json);
    let owner_cookie = sign_in_existing(&app, "sumowner").await;
    let quiet_cookie = sign_in_existing(&app, "sumquiet").await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Summary"})),
        Some(&owner_cookie),
    )
    .await;
    let community = Uuid::parse_str(created.json["community"]["id"].as_str().unwrap()).unwrap();
    for user in [noisy, quiet] {
        sqlx::query(
            "INSERT INTO community_members(community_id,user_id,joined_at) VALUES($1,$2,now())",
        )
        .bind(community)
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    }
    let audit = |event: &'static str, key: &'static str, subject: Uuid, actor: Uuid, age: i32| {
        let pool = pool.clone();
        async move {
            sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES(gen_random_uuid(),$1,$2,$3,jsonb_build_object($4::text,$5::uuid,'count',4),now()-make_interval(days=>$6))")
                .bind(community).bind(actor).bind(event).bind(key).bind(subject).bind(age)
                .execute(&pool).await.unwrap();
        }
    };
    // Two block windows of four attempts and a timeout; the reversal is not an offence.
    audit("spam.message_blocked", "unused", noisy, noisy, 1).await;
    audit("spam.message_blocked", "unused", noisy, noisy, 2).await;
    audit("member.timed_out", "user_id", noisy, owner, 3).await;
    audit("member.timeout_cleared", "user_id", noisy, owner, 0).await;
    // Only two events recently; a third is old enough to need the 90-day period.
    audit("member.timed_out", "user_id", quiet, owner, 4).await;
    audit("member.timed_out", "user_id", quiet, owner, 5).await;
    audit("member.timed_out", "user_id", quiet, owner, 60).await;
    // The caller is never listed.
    for age in 0..3 {
        audit("member.timed_out", "user_id", owner, owner, age).await;
    }
    // A former member with three reports from two people, one of them resolved.
    for (reporter, resolved) in [(noisy, true), (noisy, false), (quiet, false)] {
        sqlx::query("INSERT INTO community_reports(id,community_id,reporter_id,target_user_id,target_kind,reason,created_at,resolved_at,resolution) VALUES(gen_random_uuid(),$1,$2,$3,'user','x',now()-interval '6 days',CASE WHEN $4 THEN now() END,CASE WHEN $4 THEN 'done' END)")
            .bind(community).bind(reporter).bind(reported).bind(resolved)
            .execute(&pool).await.unwrap();
    }

    let path = format!("/api/v1/communities/{community}/moderation/repeat-offenders");
    assert_eq!(
        call(&app, Method::GET, &path, None, Some(&quiet_cookie))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let page = call(&app, Method::GET, &path, None, Some(&owner_cookie)).await;
    assert_eq!(page.status, StatusCode::OK, "{:?}", page.json);
    assert_eq!(page.json["minimum_events"], 3);
    let members = page.json["members"].as_array().unwrap();
    assert_eq!(members.len(), 2, "{:?}", page.json);
    assert_eq!(members[0]["username"], "sumnoisy");
    assert_eq!(members[0]["status"], "member");
    assert_eq!(members[0]["blocked_attempts"], 8);
    assert_eq!(members[0]["timeouts"], 1);
    assert_eq!(members[1]["username"], "sumreported");
    assert_eq!(members[1]["status"], "former");
    assert_eq!(members[1]["open_reports"], 2);
    assert_eq!(members[1]["resolved_reports"], 1);
    assert_eq!(members[1]["reporters"], 2);

    let first = call(
        &app,
        Method::GET,
        &format!("{path}?limit=1"),
        None,
        Some(&owner_cookie),
    )
    .await;
    let cursor = first.json["next_cursor"].as_str().unwrap();
    let second = call(
        &app,
        Method::GET,
        &format!("{path}?limit=1&before={cursor}"),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(second.json["members"][0]["username"], "sumreported");
    assert!(second.json["next_cursor"].is_null());

    let long = call(
        &app,
        Method::GET,
        &format!("{path}?days=90"),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(long.json["members"].as_array().unwrap().len(), 3);
    let short = call(
        &app,
        Method::GET,
        &format!("{path}?days=7"),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(short.json["members"].as_array().unwrap().len(), 2);
    for query in ["?days=14", "?days=soon", "?limit=0", "?before=bad"] {
        let rejected = call(
            &app,
            Method::GET,
            &format!("{path}{query}"),
            None,
            Some(&owner_cookie),
        )
        .await;
        assert!(rejected.status.is_client_error(), "{query}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn escalation_only_suggests_is_off_by_default_and_respects_hierarchy(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    id_of(&register(&app, "escowner").await.json);
    let spammer = id_of(&register(&app, "escspammer").await.json);
    let moderator = id_of(&register(&app, "escmod").await.json);
    let senior = id_of(&register(&app, "escsenior").await.json);
    let owner_cookie = sign_in_existing(&app, "escowner").await;
    let mod_cookie = sign_in_existing(&app, "escmod").await;
    let spammer_cookie = sign_in_existing(&app, "escspammer").await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Escalation"})),
        Some(&owner_cookie),
    )
    .await;
    let community = Uuid::parse_str(created.json["community"]["id"].as_str().unwrap()).unwrap();
    for user in [spammer, moderator, senior] {
        sqlx::query(
            "INSERT INTO community_members(community_id,user_id,joined_at) VALUES($1,$2,now())",
        )
        .bind(community)
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    }
    for (name, position, user) in [("Senior", 1, senior), ("Mods", 2, moderator)] {
        let role = Uuid::now_v7();
        sqlx::query("INSERT INTO community_roles(id,community_id,name,permissions,position,is_default) VALUES($1,$2,$3,16,$4,false)")
            .bind(role).bind(community).bind(name).bind(position).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO community_member_roles(community_id,user_id,role_id) VALUES($1,$2,$3)",
        )
        .bind(community)
        .bind(user)
        .bind(role)
        .execute(&pool)
        .await
        .unwrap();
    }
    let block = |user: Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES(gen_random_uuid(),$1,$2,'spam.message_blocked','{\"count\":5}',clock_timestamp())")
                .bind(community).bind(user).execute(&pool).await.unwrap();
        }
    };
    for user in [spammer, senior] {
        for _ in 0..3 {
            block(user).await;
        }
    }

    let settings = format!("/api/v1/communities/{community}/escalation-settings");
    let list = format!("/api/v1/communities/{community}/moderation/suggestions");
    let off = call(&app, Method::GET, &list, None, Some(&owner_cookie)).await;
    assert_eq!(off.status, StatusCode::OK, "{:?}", off.json);
    assert_eq!(off.json["enabled"], false);
    assert!(off.json["members"].as_array().unwrap().is_empty());

    // Only community managers configure it; ordinary members see nothing.
    let enable = json!({"enabled":true,"block_threshold":3,"window_hours":24,"timeout_minutes":60});
    let refused = call(
        &app,
        Method::PUT,
        &settings,
        Some(enable.clone()),
        Some(&mod_cookie),
    )
    .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    for cookie in [&mod_cookie, &spammer_cookie] {
        let read = call(&app, Method::GET, &settings, None, Some(cookie)).await;
        assert_eq!(read.status, StatusCode::NOT_FOUND);
    }
    let hidden = call(&app, Method::GET, &list, None, Some(&spammer_cookie)).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    for (key, value) in [
        ("block_threshold", 1),
        ("window_hours", 721),
        ("timeout_minutes", 0),
    ] {
        let mut invalid = enable.clone();
        invalid[key] = json!(value);
        let rejected = call(
            &app,
            Method::PUT,
            &settings,
            Some(invalid),
            Some(&owner_cookie),
        )
        .await;
        assert!(rejected.status.is_client_error(), "{key}");
    }
    let saved = call(
        &app,
        Method::PUT,
        &settings,
        Some(enable),
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(saved.status, StatusCode::NO_CONTENT, "{:?}", saved.json);

    let names = |value: &serde_json::Value| {
        value["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["username"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let all = call(&app, Method::GET, &list, None, Some(&owner_cookie)).await;
    assert_eq!(names(&all.json), ["escsenior", "escspammer"]);
    assert_eq!(all.json["members"][1]["block_records"], 3);
    assert_eq!(all.json["members"][1]["blocked_attempts"], 15);
    // A moderator is only offered members they are allowed to time out.
    let junior = call(&app, Method::GET, &list, None, Some(&mod_cookie)).await;
    assert_eq!(names(&junior.json), ["escspammer"]);
    // Suggesting never applies anything.
    let timeouts: i64 = sqlx::query_scalar("SELECT count(*) FROM community_timeouts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(timeouts, 0);

    // Dismissing someone you could not time out changes nothing.
    let above = call(
        &app,
        Method::POST,
        &format!("{list}/{senior}/dismiss"),
        None,
        Some(&mod_cookie),
    )
    .await;
    assert_eq!(above.status, StatusCode::NO_CONTENT);
    for _ in 0..2 {
        let dismissed = call(
            &app,
            Method::POST,
            &format!("{list}/{spammer}/dismiss"),
            None,
            Some(&mod_cookie),
        )
        .await;
        assert_eq!(dismissed.status, StatusCode::NO_CONTENT);
    }
    let after = call(&app, Method::GET, &list, None, Some(&owner_cookie)).await;
    assert_eq!(names(&after.json), ["escsenior"]);
    let recorded: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM community_audit_log WHERE event_type='escalation.dismissed'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(recorded, 1);

    // New blocks after the dismissal count again, and a timeout settles them.
    for _ in 0..3 {
        block(spammer).await;
    }
    let again = call(&app, Method::GET, &list, None, Some(&mod_cookie)).await;
    assert_eq!(names(&again.json), ["escspammer"]);
    let applied = call(
        &app,
        Method::PUT,
        &format!("/api/v1/communities/{community}/timeouts/{spammer}"),
        Some(json!({"duration_seconds":3600})),
        Some(&mod_cookie),
    )
    .await;
    assert_eq!(applied.status, StatusCode::NO_CONTENT, "{:?}", applied.json);
    let settled = call(&app, Method::GET, &list, None, Some(&mod_cookie)).await;
    assert!(names(&settled.json).is_empty());
    let history = call(
        &app,
        Method::GET,
        &format!(
            "/api/v1/communities/{community}/members/{spammer}/moderation-history?category=timeouts"
        ),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(history.json["entries"].as_array().unwrap().len(), 2);
}
