mod access;

#[path = "../common/mod.rs"]
mod common;

use axum::{Router, http::Method, http::StatusCode};
use common::{Options, app, call, register, sign_in, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn direct(api: &Router, cookie: &str, peer: &str) -> String {
    let reply = call(
        api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":peer})),
        Some(cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
    reply.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn send(api: &Router, cookie: &str, conversation: &str, content: &str) -> String {
    let reply = call(
        api,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/messages"),
        Some(json!({"client_message_id": Uuid::now_v7(), "content": content})),
        Some(cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
    reply.json["message"]["id"].as_str().unwrap().to_owned()
}

async fn search(api: &Router, cookie: &str, query: &str) -> common::Reply {
    call(
        api,
        Method::GET,
        &format!("/api/v1/search/messages?{query}"),
        None,
        Some(cookie),
    )
    .await
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                (byte as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn ids(body: &Value) -> Vec<String> {
    body["results"]
        .as_array()
        .unwrap_or_else(|| panic!("no results array in {body}"))
        .iter()
        .map(|hit| hit["message_id"].as_str().unwrap().to_owned())
        .collect()
}

fn texts(body: &Value) -> Vec<String> {
    body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["snippet"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn finds_substrings_case_insensitively_newest_first_with_context(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "srchalice").await;
    sign_in(&api, "srchbob").await;
    let dm = direct(&api, &alice, "srchbob").await;
    let first = send(&api, &alice, &dm, "Lunch at the Harbour cafe tomorrow").await;
    send(&api, &alice, &dm, "nothing relevant here").await;
    let third = send(&api, &alice, &dm, "  HARBOUR   meeting \n moved ").await;

    let found = search(&api, &alice, "q=harbour").await;
    assert_eq!(found.status, StatusCode::OK, "{:?}", found.json);
    assert_eq!(
        ids(&found.json),
        vec![third.clone(), first.clone()],
        "newest first"
    );
    // Partial words and mixed case match, and whitespace in snippets is collapsed.
    assert_eq!(
        texts(&search(&api, &alice, "q=arbo").await.json)[0],
        "HARBOUR meeting moved"
    );
    let hit = &found.json["results"][0];
    assert_eq!(hit["conversation_id"], dm);
    assert_eq!(hit["conversation_kind"], "direct");
    assert_eq!(hit["sender_username"], "srchalice");
    assert!(hit["channel"].is_null());
    assert_eq!(hit["sequence"], 3);
    assert!(found.json["next_cursor"].is_null());
    // The query text is trimmed.
    assert_eq!(
        ids(&search(&api, &alice, "q=%20%20harbour%20").await.json).len(),
        2
    );
    // Nothing matches an unrelated word.
    assert!(ids(&search(&api, &alice, "q=zzzzzz").await.json).is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn long_messages_return_a_snippet_around_the_match(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "snipalice").await;
    sign_in(&api, "snipbob").await;
    let dm = direct(&api, &alice, "snipbob").await;
    let long = format!("{} needle {}", "a ".repeat(150), "b ".repeat(150));
    send(&api, &alice, &dm, &long).await;
    let snippet = texts(&search(&api, &alice, "q=needle").await.json)[0].clone();
    assert!(snippet.contains("needle"));
    assert!(
        snippet.starts_with('…') && snippet.ends_with('…'),
        "{snippet}"
    );
    assert!(snippet.chars().count() < 200, "{}", snippet.chars().count());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn wildcards_are_matched_literally_and_other_scripts_work(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "wildalice").await;
    sign_in(&api, "wildbob").await;
    let dm = direct(&api, &alice, "wildbob").await;
    let percent = send(&api, &alice, &dm, "sale is 100% off").await;
    let underscore = send(&api, &alice, &dm, "see snake_case names").await;
    send(&api, &alice, &dm, "100 apples and snakeXcase").await;
    let thai = send(&api, &alice, &dm, "ไปกินข้าวที่ร้านอาหารสวัสดีครับ").await;
    let accent = send(&api, &alice, &dm, "Un café crème, s'il vous plaît").await;

    assert_eq!(
        ids(&search(&api, &alice, &format!("q={}", encode("100%")))
            .await
            .json),
        vec![percent]
    );
    assert_eq!(
        ids(&search(&api, &alice, &format!("q={}", encode("snake_c")))
            .await
            .json),
        vec![underscore]
    );
    assert_eq!(
        search(&api, &alice, &format!("q={}", encode("%")))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a single wildcard is too short to search"
    );
    assert_eq!(
        ids(&search(&api, &alice, &format!("q={}", encode("สวัสดี")))
            .await
            .json),
        vec![thai]
    );
    assert_eq!(
        ids(&search(&api, &alice, &format!("q={}", encode("CAFÉ")))
            .await
            .json),
        vec![accent]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleted_messages_disappear_and_edits_follow_the_new_text(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "editalice").await;
    sign_in(&api, "editbob").await;
    let dm = direct(&api, &alice, "editbob").await;
    let keep = send(&api, &alice, &dm, "remember the milk").await;
    let doomed = send(&api, &alice, &dm, "remember the password hunter2").await;
    let edited = send(&api, &alice, &dm, "meet at the old station").await;
    assert_eq!(ids(&search(&api, &alice, "q=remember").await.json).len(), 2);

    let deleted = call(
        &api,
        Method::DELETE,
        &format!("/api/v1/conversations/{dm}/messages/{doomed}"),
        None,
        Some(&alice),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{:?}", deleted.json);
    assert_eq!(
        ids(&search(&api, &alice, "q=remember").await.json),
        vec![keep]
    );
    assert!(ids(&search(&api, &alice, "q=hunter2").await.json).is_empty());

    let patch = call(
        &api,
        Method::PATCH,
        &format!("/api/v1/conversations/{dm}/messages/{edited}"),
        Some(json!({"content": "meet at the new airport"})),
        Some(&alice),
    )
    .await;
    assert_eq!(patch.status, StatusCode::OK, "{:?}", patch.json);
    assert!(ids(&search(&api, &alice, "q=old%20station").await.json).is_empty());
    let found = search(&api, &alice, "q=airport").await;
    assert_eq!(ids(&found.json), vec![edited]);
    assert!(found.json["results"][0]["edited_at"].is_string());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn filters_narrow_results_by_conversation_sender_and_time(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "fltalice").await;
    sign_in(&api, "fltbob").await;
    sign_in(&api, "fltcarol").await;
    let with_bob = direct(&api, &alice, "fltbob").await;
    let with_carol = direct(&api, &alice, "fltcarol").await;
    let old = send(&api, &alice, &with_bob, "budget draft one").await;
    let recent_bob = send(&api, &alice, &with_bob, "budget draft two").await;
    let carols = send(&api, &alice, &with_carol, "budget draft three").await;
    // Fix the timestamps so the date filters are deterministic.
    for (id, when) in [
        (&old, "2026-01-10T12:00:00Z"),
        (&recent_bob, "2026-03-10T12:00:00Z"),
        (&carols, "2026-05-10T12:00:00Z"),
    ] {
        sqlx::query("UPDATE messages SET created_at=$2::timestamptz WHERE id=$1")
            .bind(Uuid::parse_str(id).unwrap())
            .bind(when)
            .execute(&pool)
            .await
            .unwrap();
    }
    assert_eq!(
        ids(&search(&api, &alice, "q=budget").await.json),
        vec![carols.clone(), recent_bob.clone(), old.clone()]
    );
    assert_eq!(
        ids(&search(
            &api,
            &alice,
            &format!("q=budget&conversation_id={with_bob}")
        )
        .await
        .json),
        vec![recent_bob.clone(), old.clone()]
    );
    assert_eq!(
        ids(&search(&api, &alice, "q=budget&from=FLTALICE").await.json).len(),
        3,
        "sender filter ignores case"
    );
    assert!(ids(&search(&api, &alice, "q=budget&from=fltbob").await.json).is_empty());
    let since = encode("2026-02-01T00:00:00Z");
    let until = encode("2026-04-01T00:00:00Z");
    assert_eq!(
        ids(&search(&api, &alice, &format!("q=budget&since={since}"))
            .await
            .json),
        vec![carols.clone(), recent_bob.clone()]
    );
    assert_eq!(
        ids(&search(&api, &alice, &format!("q=budget&until={until}"))
            .await
            .json),
        vec![recent_bob.clone(), old.clone()]
    );
    assert_eq!(
        ids(&search(
            &api,
            &alice,
            &format!("q=budget&since={since}&until={until}")
        )
        .await
        .json),
        vec![recent_bob]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn paging_uses_a_stable_composite_cursor(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "pagalice").await;
    sign_in(&api, "pagbob").await;
    let dm = direct(&api, &alice, "pagbob").await;
    let uuid = Uuid::parse_str(&dm).unwrap();
    let bob_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='pagbob'")
        .fetch_one(&pool)
        .await
        .unwrap();
    // 25 matches, six of them sharing one timestamp to exercise ties.
    sqlx::query("INSERT INTO messages(id,conversation_id,sequence,sender_id,client_message_id,content,request_fingerprint,created_at) SELECT gen_random_uuid(),$1,g,$2,gen_random_uuid(),'ticket '||g,decode(repeat('00',32),'hex'),'2026-06-01T00:00:00Z'::timestamptz+(CASE WHEN g<=6 THEN 100 ELSE g END)*interval '1 minute' FROM generate_series(1,25) g")
        .bind(uuid)
        .bind(bob_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE conversations SET last_sequence=25 WHERE id=$1")
        .bind(uuid)
        .execute(&pool)
        .await
        .unwrap();

    let first = search(&api, &alice, "q=ticket&limit=10").await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.json);
    let mut seen = ids(&first.json);
    assert_eq!(seen.len(), 10);
    let mut cursor = first.json["next_cursor"].as_str().unwrap().to_owned();
    // A new matching message arrives while the client is on page one.
    send(&api, &alice, &dm, "ticket arrived mid-paging").await;
    loop {
        let page = search(&api, &alice, &format!("q=ticket&limit=10&before={cursor}")).await;
        assert_eq!(page.status, StatusCode::OK, "{:?}", page.json);
        seen.extend(ids(&page.json));
        match page.json["next_cursor"].as_str() {
            Some(next) => cursor = next.to_owned(),
            None => break,
        }
    }
    assert_eq!(seen.len(), 25, "nothing skipped");
    assert_eq!(
        seen.iter().collect::<std::collections::HashSet<_>>().len(),
        25,
        "nothing repeated"
    );
    // The new message heads a fresh first page.
    let fresh = search(&api, &alice, "q=ticket&limit=1").await;
    assert_eq!(texts(&fresh.json), vec!["ticket arrived mid-paging"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn invalid_requests_are_rejected_with_a_clear_error(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "invalice").await;
    let long = "x".repeat(101);
    let cases = [
        "".to_owned(),
        "q=".to_owned(),
        "q=a".to_owned(),
        "q=%20%20a%20".to_owned(),
        format!("q={long}"),
        "q=hello&limit=0".to_owned(),
        "q=hello&limit=51".to_owned(),
        "q=hello&before=garbage".to_owned(),
        "q=hello&before=1_not-a-uuid".to_owned(),
        "q=hello&since=yesterday".to_owned(),
        "q=hello&until=2026-13-45".to_owned(),
        format!(
            "q=hello&since={}&until={}",
            encode("2026-05-01T00:00:00Z"),
            encode("2026-04-01T00:00:00Z")
        ),
        "q=hello&from=".to_owned(),
        format!("q=hello&from={}", "n".repeat(65)),
    ];
    for query in cases {
        let reply = search(&api, &alice, &query).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{query}: {:?}",
            reply.json
        );
        assert_eq!(reply.json["error"]["code"], "INVALID_SEARCH", "{query}");
    }
    // A malformed conversation id is rejected by the query parser.
    assert_eq!(
        search(&api, &alice, "q=hello&conversation_id=nope")
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    // The longest allowed text is fine.
    assert_eq!(
        search(&api, &alice, &format!("q={}", "x".repeat(100)))
            .await
            .status,
        StatusCode::OK
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_trigram_index_serves_substring_searches(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "idxalice").await;
    sign_in(&api, "idxbob").await;
    let dm = direct(&api, &alice, "idxbob").await;
    let uuid = Uuid::parse_str(&dm).unwrap();
    let alice_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='idxalice'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,sequence,sender_id,client_message_id,content,request_fingerprint,created_at) SELECT gen_random_uuid(),$1,g,$2,gen_random_uuid(),'message number '||g||' '||md5(g::text),decode(repeat('00',32),'hex'),now() FROM generate_series(1,30000) g")
        .bind(uuid)
        .bind(alice_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ANALYZE messages")
        .execute(&pool)
        .await
        .unwrap();
    let plan: Vec<String> = sqlx::query_scalar("EXPLAIN SELECT id FROM messages WHERE deleted_at IS NULL AND content ILIKE '%number 29999 %' ESCAPE '\\'")
        .fetch_all(&pool)
        .await
        .unwrap();
    let plan = plan.join("\n");
    assert!(
        plan.contains("messages_content_trgm_idx"),
        "expected the trigram index in the plan:\n{plan}"
    );
}
