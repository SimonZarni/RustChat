//! Moderators stopping video, and the per-room video limit. The voice server is
//! a fake that records what it is asked to do.

mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use common::{Options, app, call, sign_in};
use hmac::{Hmac, Mac, digest::KeyInit};
use rustchat_application::{communities::MediaSource, error::AppError, ports::VoiceRooms};
use rustchat_domain::identity::UserId;
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;

const KEY: &str = "test-api-key";
const SECRET: &str = "test-secret-with-enough-entropy";

#[derive(Default)]
struct FakeRooms {
    changes: Mutex<Vec<(String, String, Vec<MediaSource>)>>,
    streams: Mutex<u32>,
}

impl FakeRooms {
    fn taken(&self) -> Vec<(String, String, Vec<MediaSource>)> {
        std::mem::take(&mut *self.changes.lock().unwrap())
    }
}

#[async_trait]
impl VoiceRooms for FakeRooms {
    async fn set_publish_sources(
        &self,
        room: &str,
        user: UserId,
        sources: &[MediaSource],
    ) -> Result<(), AppError> {
        let change = (room.into(), user.as_uuid().to_string(), sources.to_vec());
        self.changes.lock().unwrap().push(change);
        Ok(())
    }

    async fn video_streams(&self, _room: &str) -> Result<u32, AppError> {
        Ok(*self.streams.lock().unwrap())
    }
}

const MICROPHONE: [MediaSource; 1] = [MediaSource::Microphone];
const EVERYTHING: [MediaSource; 3] = [
    MediaSource::Microphone,
    MediaSource::Camera,
    MediaSource::ScreenShare,
];

struct Person {
    cookie: String,
    id: String,
}

async fn person(api: &Router, name: &str) -> Person {
    let cookie = sign_in(api, name).await;
    let me = call(api, Method::GET, "/api/v1/auth/me", None, Some(&cookie)).await;
    let id = me.json["user"]["id"].as_str().unwrap().to_owned();
    Person { cookie, id }
}

/// A voice channel where everyone may use video, with an owner and two members.
struct Stage {
    api: Router,
    rooms: Arc<FakeRooms>,
    community: String,
    channel: String,
    owner: Person,
    member: Person,
    other: Person,
}

impl Stage {
    async fn new(pool: PgPool) -> Self {
        let rooms = Arc::new(FakeRooms::default());
        let api = app(
            pool,
            Options {
                voice: Some(rustchat_http::VoiceConfig {
                    url: "wss://voice.example.test".into(),
                    api_key: KEY.into(),
                    api_secret: SECRET.into(),
                }),
                video: true,
                video_limit: Some(2),
                voice_rooms: Some(rooms.clone()),
                ..Options::default()
            },
        );
        let owner = person(&api, "stageowner").await;
        let member = person(&api, "stagemember").await;
        let other = person(&api, "stageother").await;
        let community = create(&api, &owner, "/api/v1/communities", json!({"name":"Stage"})).await
            ["community"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        for joiner in [&member, &other] {
            join(&api, &owner, joiner, &community).await;
        }
        let path = format!("/api/v1/communities/{community}/channels");
        let body = json!({"name":"stage","channel_type":"voice"});
        let channel = create(&api, &owner, &path, body).await["channel"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let stage = Self {
            api,
            rooms,
            community,
            channel,
            owner,
            member,
            other,
        };
        stage.allow_video_for_everyone().await;
        stage
    }

    async fn allow_video_for_everyone(&self) {
        let path = format!("/api/v1/communities/{}/roles", self.community);
        let roles = call(
            &self.api,
            Method::GET,
            &path,
            None,
            Some(&self.owner.cookie),
        )
        .await;
        let default_role = roles.json["roles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|role| role["is_default"] == true)
            .unwrap()["id"]
            .as_str()
            .unwrap();
        let path = format!(
            "/api/v1/channels/{}/permissions/{default_role}",
            self.channel
        );
        let allow = json!({"allow":3072,"deny":0});
        let set = call(
            &self.api,
            Method::PUT,
            &path,
            Some(allow),
            Some(&self.owner.cookie),
        )
        .await;
        assert_eq!(set.status, StatusCode::NO_CONTENT, "{:?}", set.json);
    }

    /// Gives `who` a role holding Manage members, ranked below any made before.
    async fn make_moderator(&self, who: &Person, role: &str) {
        let path = format!("/api/v1/communities/{}/roles", self.community);
        let body = json!({"name":role,"permissions":16});
        let made = create(&self.api, &self.owner, &path, body).await;
        let role = made["role"]["id"].as_str().unwrap();
        let path = format!(
            "/api/v1/communities/{}/members/{}/roles/{role}",
            self.community, who.id
        );
        let given = call(
            &self.api,
            Method::POST,
            &path,
            None,
            Some(&self.owner.cookie),
        )
        .await;
        assert_eq!(given.status, StatusCode::NO_CONTENT, "{:?}", given.json);
    }

    async fn restriction(&self, method: Method, by: &Person, of: &Person) -> StatusCode {
        let path = format!(
            "/api/v1/channels/{}/video-restrictions/{}",
            self.channel, of.id
        );
        call(&self.api, method, &path, None, Some(&by.cookie))
            .await
            .status
    }

    async fn listing(&self, who: &Person) -> Value {
        let path = format!("/api/v1/channels/{}/video-restrictions", self.channel);
        call(&self.api, Method::GET, &path, None, Some(&who.cookie))
            .await
            .json
    }

    async fn sources(&self, who: &Person) -> Value {
        let path = format!("/api/v1/channels/{}/voice-token", self.channel);
        call(&self.api, Method::POST, &path, None, Some(&who.cookie))
            .await
            .json["sources"]
            .clone()
    }

    fn room(&self) -> String {
        format!("rustchat-{}", self.channel)
    }

    /// Delivers a signed "track published" event, as LiveKit would.
    async fn published(&self, who: &Person, source: &str) -> StatusCode {
        let body = json!({
            "event": "track_published",
            "room": {"name": self.room()},
            "participant": {"identity": who.id},
            "track": {"source": source},
        })
        .to_string();
        let request = Request::builder()
            .method(Method::POST)
            .uri("/webhooks/livekit")
            .header("authorization", signature(body.as_bytes()))
            .body(Body::from(body))
            .unwrap();
        self.api.clone().oneshot(request).await.unwrap().status()
    }
}

fn signature(body: &[u8]) -> String {
    let claims = json!({"iss": KEY, "sha256": STANDARD.encode(Sha256::digest(body))});
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let signed = format!("{header}.{payload}");
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(signed.as_bytes());
    format!(
        "{signed}.{}",
        URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
    )
}

async fn create(api: &Router, by: &Person, path: &str, body: Value) -> Value {
    let made = call(api, Method::POST, path, Some(body), Some(&by.cookie)).await;
    assert!(made.status.is_success(), "{path}: {:?}", made.json);
    made.json
}

async fn join(api: &Router, owner: &Person, joiner: &Person, community: &str) {
    let path = format!("/api/v1/communities/{community}/invites");
    let body = json!({"ttl_seconds":3600,"max_uses":1});
    let invite = create(api, owner, &path, body).await;
    let body = json!({"invite_code": invite["invite_code"]});
    create(api, joiner, "/api/v1/communities/join", body).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_block_stops_video_until_it_is_lifted(pool: PgPool) {
    let stage = Stage::new(pool.clone()).await;
    let (owner, member) = (&stage.owner, &stage.member);
    let everything = json!(["microphone", "camera", "screen_share"]);
    assert_eq!(stage.sources(member).await, everything);

    let blocked = stage.restriction(Method::PUT, owner, member).await;
    assert_eq!(blocked, StatusCode::NO_CONTENT);
    let expected = (stage.room(), member.id.clone(), MICROPHONE.to_vec());
    assert_eq!(stage.rooms.taken(), [expected]);
    // Rejoining does not undo it.
    assert_eq!(stage.sources(member).await, json!(["microphone"]));
    let listed = stage.listing(owner).await;
    assert_eq!(listed["members"][0]["user_id"], member.id);
    // A repeat reaches the voice server again but is not a second action.
    let again = stage.restriction(Method::PUT, owner, member).await;
    assert_eq!(again, StatusCode::NO_CONTENT);

    stage.rooms.taken();
    let lifted = stage.restriction(Method::DELETE, owner, member).await;
    assert_eq!(lifted, StatusCode::NO_CONTENT);
    let expected = (stage.room(), member.id.clone(), EVERYTHING.to_vec());
    assert_eq!(stage.rooms.taken(), [expected]);
    assert_eq!(stage.sources(member).await, everything);

    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT event_type FROM community_audit_log WHERE event_type LIKE 'voice.%' ORDER BY created_at, id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audited, ["voice.video_restricted", "voice.video_restored"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_someone_who_outranks_the_member_may_block(pool: PgPool) {
    let stage = Stage::new(pool).await;
    let (owner, senior, junior) = (&stage.owner, &stage.member, &stage.other);
    let refused = StatusCode::NOT_FOUND;

    assert_eq!(
        stage.restriction(Method::PUT, senior, junior).await,
        refused
    );
    assert_eq!(
        stage.listing(senior).await,
        json!({"can_moderate":false,"members":[]})
    );

    stage.make_moderator(senior, "seniors").await;
    stage.make_moderator(junior, "juniors").await;
    assert_eq!(
        stage.restriction(Method::PUT, junior, senior).await,
        refused
    );
    assert_eq!(stage.restriction(Method::PUT, senior, owner).await, refused);
    assert_eq!(
        stage.restriction(Method::PUT, senior, senior).await,
        refused
    );
    assert!(stage.rooms.taken().is_empty());

    let allowed = stage.restriction(Method::PUT, senior, junior).await;
    assert_eq!(allowed, StatusCode::NO_CONTENT);
    // The blocked person cannot lift it themselves.
    assert_eq!(
        stage.restriction(Method::DELETE, junior, junior).await,
        refused
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn video_over_the_limit_is_stopped_and_may_be_retried(pool: PgPool) {
    let stage = Stage::new(pool).await;
    let member = &stage.member;

    *stage.rooms.streams.lock().unwrap() = 2;
    assert_eq!(
        stage.published(member, "CAMERA").await,
        StatusCode::NO_CONTENT
    );
    assert!(
        stage.rooms.taken().is_empty(),
        "the limit itself is allowed"
    );

    *stage.rooms.streams.lock().unwrap() = 3;
    assert_eq!(
        stage.published(member, "MICROPHONE").await,
        StatusCode::NO_CONTENT
    );
    assert!(stage.rooms.taken().is_empty(), "audio is not limited");
    assert_eq!(
        stage.published(member, "SCREEN_SHARE").await,
        StatusCode::NO_CONTENT
    );
    let room = stage.room();
    assert_eq!(
        stage.rooms.taken(),
        [
            (room.clone(), member.id.clone(), MICROPHONE.to_vec()),
            (room, member.id.clone(), EVERYTHING.to_vec()),
        ]
    );
}
