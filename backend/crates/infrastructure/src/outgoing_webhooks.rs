//! Outgoing webhook management and bounded, SSRF-safe delivery.
use aes_gcm::{
    Aes256Gcm, Key, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use rustchat_application::{
    error::AppError,
    outgoing_webhooks::{
        CreateOutgoingWebhook, Delivery, OutgoingWebhook, OutgoingWebhooks, UpdateOutgoingWebhook,
    },
};
use sha2::Sha256;
use sqlx::{PgPool, Row};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;
pub struct PgOutgoingWebhooks {
    pool: PgPool,
    key: [u8; 32],
}
impl PgOutgoingWebhooks {
    pub fn new(pool: PgPool, key: [u8; 32]) -> Self {
        Self { pool, key }
    }
    fn signing_key(&self, id: Uuid) -> Result<[u8; 32], AppError> {
        let mut mac = <HmacSha256 as hmac::digest::KeyInit>::new_from_slice(&self.key)
            .map_err(AppError::internal)?;
        mac.update(b"rustchat-outgoing-webhook-signing-v1");
        mac.update(id.as_bytes());
        Ok(mac.finalize().into_bytes().into())
    }
    fn cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new(&Key::<Aes256Gcm>::from(self.key))
    }
    fn seal(&self, id: Uuid, value: &[u8]) -> Result<(Vec<u8>, [u8; 12]), AppError> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(AppError::internal)?;
        let sealed = self
            .cipher()
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: value,
                    aad: id.as_bytes(),
                },
            )
            .map_err(|_| AppError::internal("could not seal webhook destination"))?;
        Ok((sealed, nonce))
    }
    fn open(&self, id: Uuid, data: &[u8], nonce: &[u8]) -> Result<String, AppError> {
        let nonce: [u8; 12] = nonce
            .try_into()
            .map_err(|_| AppError::internal("invalid webhook nonce"))?;
        let bytes = self
            .cipher()
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: data,
                    aad: id.as_bytes(),
                },
            )
            .map_err(|_| AppError::internal("could not open webhook destination"))?;
        String::from_utf8(bytes).map_err(AppError::internal)
    }
    async fn permitted(&self, user: Uuid, community: Uuid) -> Result<(), AppError> {
        let allowed: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,2)")
            .bind(user)
            .bind(community)
            .fetch_one(&self.pool)
            .await
            .map_err(AppError::internal)?;
        if allowed {
            Ok(())
        } else {
            Err(AppError::NotFound)
        }
    }
}
fn valid_url(input: &str) -> Result<reqwest::Url, AppError> {
    if input.len() > 2048 {
        return Err(AppError::InvalidOutgoingWebhook);
    }
    let url = reqwest::Url::parse(input).map_err(|_| AppError::InvalidOutgoingWebhook)?;
    if url.as_str().len() > 2048
        || url.host_str().is_some_and(|host| host.len() > 253)
        || url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::InvalidOutgoingWebhook);
    }
    if let Some(host) = url.host_str() {
        if host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
            return Err(AppError::InvalidOutgoingWebhook);
        }
        if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
            && !public_ip(ip)
        {
            return Err(AppError::InvalidOutgoingWebhook);
        }
    }
    Ok(url)
}
fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a == 10
                || a == 127
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && (b == 168 || b == 0 || (b == 88 && c == 99)))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113))
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            (s[0] & 0xe000) == 0x2000
                && !(s[0] == 0x2001 && ((s[1] & 0xfe00) == 0 || s[1] == 0x0db8))
                && s[0] != 0x2002
                && s[0] != 0x3ffe
                && !(s[0] == 0x3fff && (s[1] & 0xf000) == 0)
        }
    }
}
fn sign(key: &[u8; 32], timestamp: &str, body: &[u8]) -> Result<String, AppError> {
    let mut mac =
        <HmacSha256 as hmac::digest::KeyInit>::new_from_slice(key).map_err(AppError::internal)?;
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(body);
    Ok(URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}
fn webhook_from(r: &sqlx::postgres::PgRow) -> Result<OutgoingWebhook, AppError> {
    Ok(OutgoingWebhook {
        id: r.try_get("id").map_err(AppError::internal)?,
        name: r.try_get("name").map_err(AppError::internal)?,
        destination_host: r.try_get("destination_host").map_err(AppError::internal)?,
        events: r.try_get("events").map_err(AppError::internal)?,
        enabled: r.try_get("enabled").map_err(AppError::internal)?,
        dropped_events: r.try_get("dropped_events").map_err(AppError::internal)?,
        created_at: r.try_get("created_at").map_err(AppError::internal)?,
    })
}
#[async_trait]
impl OutgoingWebhooks for PgOutgoingWebhooks {
    async fn create(
        &self,
        user: Uuid,
        community: Uuid,
        input: CreateOutgoingWebhook,
    ) -> Result<(OutgoingWebhook, String), AppError> {
        let name = input.name.trim();
        let url = valid_url(&input.destination)?;
        if name.is_empty()
            || name.chars().count() > 80
            || name.chars().any(char::is_control)
            || input.events.is_empty()
            || input.events.len() > 2
            || input
                .events
                .iter()
                .any(|v| v != "message.created" && v != "member.joined")
            || (input.events.len() == 2 && input.events[0] == input.events[1])
        {
            return Err(AppError::InvalidOutgoingWebhook);
        }
        let id = Uuid::now_v7();
        let (sealed, nonce) = self.seal(id, url.as_str().as_bytes())?;
        let host = url.host_str().ok_or(AppError::InvalidOutgoingWebhook)?;
        let mut tx = self.pool.begin().await.map_err(AppError::internal)?;
        let permitted:Option<Uuid>=sqlx::query_scalar("SELECT id FROM communities WHERE id=$1 AND community_has_permission($2,id,2) FOR UPDATE").bind(community).bind(user).fetch_optional(&mut *tx).await.map_err(AppError::internal)?;
        if permitted.is_none() {
            return Err(AppError::NotFound);
        }
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM outgoing_webhooks WHERE community_id=$1")
                .bind(community)
                .fetch_one(&mut *tx)
                .await
                .map_err(AppError::internal)?;
        if count >= 10 {
            return Err(AppError::InvalidOutgoingWebhook);
        }
        let row=sqlx::query("INSERT INTO outgoing_webhooks(id,community_id,created_by,name,destination_ciphertext,destination_nonce,destination_host,events) VALUES($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id,name,destination_host,events,enabled,dropped_events,created_at").bind(id).bind(community).bind(user).bind(name).bind(sealed).bind(nonce.as_slice()).bind(host).bind(&input.events).fetch_one(&mut *tx).await.map_err(AppError::internal)?;
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'outgoing_webhook.created',jsonb_build_object('webhook_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community).bind(user).bind(id).execute(&mut *tx).await.map_err(AppError::internal)?;
        tx.commit().await.map_err(AppError::internal)?;
        Ok((
            webhook_from(&row)?,
            URL_SAFE_NO_PAD.encode(self.signing_key(id)?),
        ))
    }
    async fn list(&self, user: Uuid, community: Uuid) -> Result<Vec<OutgoingWebhook>, AppError> {
        self.permitted(user, community).await?;
        let rows=sqlx::query("SELECT id,name,destination_host,events,enabled,dropped_events,created_at FROM outgoing_webhooks WHERE community_id=$1 AND community_has_permission($2,community_id,2) ORDER BY created_at,id LIMIT 10").bind(community).bind(user).fetch_all(&self.pool).await.map_err(AppError::internal)?;
        rows.iter().map(webhook_from).collect()
    }
    async fn delete(&self, user: Uuid, community: Uuid, id: Uuid) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(AppError::internal)?;
        let deleted=sqlx::query("DELETE FROM outgoing_webhooks WHERE id=$1 AND community_id=$2 AND community_has_permission($3,community_id,2)").bind(id).bind(community).bind(user).execute(&mut *tx).await.map_err(AppError::internal)?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'outgoing_webhook.deleted',jsonb_build_object('webhook_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community).bind(user).bind(id).execute(&mut *tx).await.map_err(AppError::internal)?;
        tx.commit().await.map_err(AppError::internal)?;
        Ok(())
    }
    async fn update(
        &self,
        user: Uuid,
        community: Uuid,
        id: Uuid,
        input: UpdateOutgoingWebhook,
    ) -> Result<(), AppError> {
        if input.events.is_empty()
            || input.events.len() > 2
            || input
                .events
                .iter()
                .any(|v| v != "message.created" && v != "member.joined")
            || (input.events.len() == 2 && input.events[0] == input.events[1])
        {
            return Err(AppError::InvalidOutgoingWebhook);
        }
        let mut tx = self.pool.begin().await.map_err(AppError::internal)?;
        let changed=sqlx::query("UPDATE outgoing_webhooks SET enabled=$4,events=$5 WHERE id=$1 AND community_id=$2 AND community_has_permission($3,community_id,2)").bind(id).bind(community).bind(user).bind(input.enabled).bind(&input.events).execute(&mut *tx).await.map_err(AppError::internal)?;
        if changed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("DELETE FROM outgoing_webhook_deliveries WHERE webhook_id=$1 AND completed_at IS NULL AND (NOT $2 OR NOT event_type=ANY($3))").bind(id).bind(input.enabled).bind(&input.events).execute(&mut *tx).await.map_err(AppError::internal)?;
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'outgoing_webhook.updated',jsonb_build_object('webhook_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community).bind(user).bind(id).execute(&mut *tx).await.map_err(AppError::internal)?;
        tx.commit().await.map_err(AppError::internal)?;
        Ok(())
    }
    async fn deliveries(
        &self,
        user: Uuid,
        community: Uuid,
        id: Uuid,
        before: Option<Uuid>,
    ) -> Result<Vec<Delivery>, AppError> {
        let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM outgoing_webhooks WHERE id=$1 AND community_id=$2 AND community_has_permission($3,community_id,2))").bind(id).bind(community).bind(user).fetch_one(&self.pool).await.map_err(AppError::internal)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let rows=sqlx::query("SELECT d.id,d.event_type,d.attempts,d.outcome,d.last_status,d.created_at FROM outgoing_webhook_deliveries d JOIN outgoing_webhooks w ON w.id=d.webhook_id WHERE d.webhook_id=$1 AND w.community_id=$2 AND community_has_permission($3,w.community_id,2) AND ($4::uuid IS NULL OR (d.created_at,d.id)<(SELECT created_at,id FROM outgoing_webhook_deliveries WHERE id=$4 AND webhook_id=$1)) ORDER BY d.created_at DESC,d.id DESC LIMIT 50").bind(id).bind(community).bind(user).bind(before).fetch_all(&self.pool).await.map_err(AppError::internal)?;
        rows.iter()
            .map(|r| {
                Ok(Delivery {
                    id: r.try_get("id").map_err(AppError::internal)?,
                    event_type: r.try_get("event_type").map_err(AppError::internal)?,
                    attempts: r.try_get("attempts").map_err(AppError::internal)?,
                    outcome: r.try_get("outcome").map_err(AppError::internal)?,
                    last_status: r.try_get("last_status").map_err(AppError::internal)?,
                    created_at: r.try_get("created_at").map_err(AppError::internal)?,
                })
            })
            .collect()
    }
}

impl PgOutgoingWebhooks {
    pub fn spawn(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                if self.cleanup().await.is_err() {
                    tracing::warn!("outgoing webhook cleanup failed");
                }
                for _ in 0..20 {
                    match self.deliver_one().await {
                        Ok(true) => {}
                        Ok(false) => break,
                        Err(_) => {
                            tracing::warn!("outgoing webhook worker failed");
                            break;
                        }
                    }
                }
            }
        })
    }
    async fn cleanup(&self) -> Result<(), AppError> {
        sqlx::query("UPDATE outgoing_webhook_deliveries SET outcome='failed',completed_at=now(),claimed_until=NULL,claim_token=NULL WHERE id IN (SELECT id FROM outgoing_webhook_deliveries WHERE completed_at IS NULL AND attempts>=5 AND (claimed_until IS NULL OR claimed_until<now()) ORDER BY created_at LIMIT 100 FOR UPDATE SKIP LOCKED)").execute(&self.pool).await.map_err(AppError::internal)?;
        sqlx::query("DELETE FROM outgoing_webhook_deliveries WHERE id IN (SELECT id FROM outgoing_webhook_deliveries WHERE completed_at < now()-interval '30 days' OR (completed_at IS NULL AND created_at < now()-interval '7 days' AND (claimed_until IS NULL OR claimed_until < now())) ORDER BY created_at LIMIT 100 FOR UPDATE SKIP LOCKED)").execute(&self.pool).await.map_err(AppError::internal)?;
        Ok(())
    }
    pub async fn deliver_one(&self) -> Result<bool, AppError> {
        let claim = Uuid::now_v7();
        let row=sqlx::query("WITH next AS (SELECT d.id FROM outgoing_webhook_deliveries d JOIN outgoing_webhooks w ON w.id=d.webhook_id WHERE d.completed_at IS NULL AND d.attempts<5 AND d.next_attempt_at<=now() AND (d.claimed_until IS NULL OR d.claimed_until<now()) AND w.enabled ORDER BY d.next_attempt_at,d.id LIMIT 1 FOR UPDATE OF d SKIP LOCKED) UPDATE outgoing_webhook_deliveries d SET claim_token=$1,claimed_until=now()+interval '30 seconds',attempts=d.attempts+1 FROM next,outgoing_webhooks w WHERE d.id=next.id AND w.id=d.webhook_id RETURNING d.id,d.webhook_id,d.event_type,d.payload,d.attempts,w.destination_ciphertext,w.destination_nonce")
            .bind(claim).fetch_optional(&self.pool).await.map_err(AppError::internal)?;
        let Some(row) = row else { return Ok(false) };
        let id: Uuid = row.try_get("id").map_err(AppError::internal)?;
        let webhook: Uuid = row.try_get("webhook_id").map_err(AppError::internal)?;
        let event: String = row.try_get("event_type").map_err(AppError::internal)?;
        let payload: serde_json::Value = row.try_get("payload").map_err(AppError::internal)?;
        let attempts: i32 = row.try_get("attempts").map_err(AppError::internal)?;
        let destination: Vec<u8> = row
            .try_get("destination_ciphertext")
            .map_err(AppError::internal)?;
        let nonce: Vec<u8> = row
            .try_get("destination_nonce")
            .map_err(AppError::internal)?;
        let body = serde_json::to_vec(&serde_json::json!({"id":id,"event":event,"data":payload}))
            .map_err(AppError::internal)?;
        let status = match self.open(webhook, &destination, &nonce) {
            Ok(url) => self.send(&url, webhook, id, &body).await,
            Err(_) => None,
        };
        let success = status.is_some_and(|s| (200..300).contains(&s));
        let done = success || attempts >= 5;
        let outcome = if success {
            Some("delivered")
        } else if done {
            Some("failed")
        } else {
            None
        };
        let delay = match attempts {
            1 => 60,
            2 => 300,
            3 => 900,
            _ => 3600,
        };
        sqlx::query("UPDATE outgoing_webhook_deliveries SET last_status=$3,outcome=$4,completed_at=CASE WHEN $5 THEN now() END,next_attempt_at=now()+$6 * interval '1 second',claimed_until=NULL,claim_token=NULL WHERE id=$1 AND claim_token=$2")
            .bind(id).bind(claim).bind(status.map(i32::from)).bind(outcome).bind(done).bind(delay).execute(&self.pool).await.map_err(AppError::internal)?;
        Ok(true)
    }
    async fn send(&self, destination: &str, webhook: Uuid, id: Uuid, body: &[u8]) -> Option<u16> {
        let url = valid_url(destination).ok()?;
        let host = url.host_str()?.trim_matches(['[', ']']);
        let port = url.port_or_known_default()?;
        let addresses: Vec<SocketAddr> = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::lookup_host((host, port)),
        )
        .await
        .ok()?
        .ok()?
        .collect();
        if addresses.is_empty()
            || addresses.len() > 32
            || addresses.iter().any(|a| !public_ip(a.ip()))
        {
            return None;
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .resolve_to_addrs(host, &addresses)
            .build()
            .ok()?;
        self.send_request(&client, url, webhook, id, body).await
    }
    async fn send_request(
        &self,
        client: &reqwest::Client,
        url: reqwest::Url,
        webhook: Uuid,
        id: Uuid,
        body: &[u8],
    ) -> Option<u16> {
        let key = self.signing_key(webhook).ok()?;
        let timestamp = time::OffsetDateTime::now_utc().unix_timestamp().to_string();
        let signature = sign(&key, &timestamp, body).ok()?;
        let response = client
            .post(url)
            .header("content-type", "application/json")
            .header("x-rustchat-delivery", id.to_string())
            .header("x-rustchat-timestamp", timestamp)
            .header("x-rustchat-signature", format!("v1={signature}"))
            .body(body.to_vec())
            .send()
            .await
            .ok()?;
        Some(response.status().as_u16())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[test]
    fn rejects_private_reserved_and_non_https_destinations() {
        for value in [
            "http://example.com/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://localhost/",
            "https://user@example.com/",
            "https://169.254.169.254/",
        ] {
            assert!(valid_url(value).is_err(), "{value}");
        }
        for value in [
            "10.0.0.1",
            "100.64.0.1",
            "192.168.1.1",
            "198.51.100.1",
            "::1",
            "::ffff:127.0.0.1",
            "2001:db8::1",
        ] {
            assert!(!public_ip(value.parse().unwrap()), "{value}");
        }
        assert!(public_ip("8.8.8.8".parse().unwrap()));
        assert!(valid_url("https://example.com/events").is_ok());
    }
    #[test]
    fn signs_timestamp_and_exact_body() {
        let key = std::array::from_fn(|i| i as u8);
        assert_eq!(
            sign(&key, "123", b"hello").unwrap(),
            "ZJRKN_CJJ8ED3cMH-5NDzEUE1gIfcBP__t48LEu5cyA"
        );
        assert_ne!(
            sign(&key, "123", b"hello").unwrap(),
            sign(&key, "124", b"hello").unwrap()
        );
    }
    #[tokio::test]
    async fn request_contains_verifiable_signature_and_stable_delivery_id() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let receive = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 2048];
            while !bytes.ends_with(b"{\"data\":1}") {
                let n = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut chunk))
                    .await
                    .unwrap()
                    .unwrap();
                assert!(n > 0 && bytes.len() + n <= 8192);
                bytes.extend_from_slice(&chunk[..n]);
            }
            socket
                .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8(bytes).unwrap()
        });
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://unused:unused@127.0.0.1/unused")
            .unwrap();
        let service = PgOutgoingWebhooks::new(pool, [7; 32]);
        let id = Uuid::now_v7();
        let hook = Uuid::now_v7();
        let body = b"{\"data\":1}";
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let status = service
            .send_request(
                &client,
                format!("http://{address}/hook").parse().unwrap(),
                hook,
                id,
                body,
            )
            .await;
        assert_eq!(status, Some(204));
        let request = receive.await.unwrap();
        let header = |name: &str| {
            request
                .lines()
                .find_map(|line| {
                    line.split_once(':')
                        .filter(|(key, _)| key.eq_ignore_ascii_case(name))
                        .map(|(_, value)| value.trim())
                })
                .unwrap()
        };
        assert_eq!(header("x-rustchat-delivery"), id.to_string());
        assert_eq!(
            header("x-rustchat-signature"),
            format!(
                "v1={}",
                sign(
                    &service.signing_key(hook).unwrap(),
                    header("x-rustchat-timestamp"),
                    body
                )
                .unwrap()
            )
        );
        assert!(request.ends_with(std::str::from_utf8(body).unwrap()));
    }
}
