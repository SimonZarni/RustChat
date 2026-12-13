//! Composition root: builds concrete dependencies and runs the server.

use std::{net::SocketAddr, sync::Arc};

use rustchat_application::{
    attachments::{AttachmentConfig, AttachmentService},
    auth::{AuthConfig, AuthService, SessionLifecycle},
    communities::{CommunityService, CommunityServiceConfig},
    conversations::{ConversationConfig, ConversationService},
    error::AppError,
    messages::{MessageConfig, MessageService},
    notifications::NotificationService,
    ratelimit::ApiRateLimiter,
    social::SocialService,
};
use rustchat_http::{AppEvents, AppState, HttpConfig, VoiceConfig, cluster, router};
use rustchat_infrastructure::{
    attachments::S3AttachmentStorage,
    cluster::{PgEventBus, PgPresenceStore},
    livekit::LiveKitRooms,
    mfa::AesGcmTotpEngine,
    outgoing_webhooks::PgOutgoingWebhooks,
    postgres::{
        self, PgAttachmentRepository, PgCommunityRepository, PgConversationRepository,
        PgMessageRepository, PgMfaRepository, PgNotificationRepository, PgOutboxRepository,
        PgSessionRepository, PgSocialRepository, PgUserRepository,
    },
    ratelimit::{InMemoryRateLimiter, PgRateLimiter},
    scanner::ClamAvScanner,
    security::{Argon2Hasher, OsTokenService, SystemClock},
    web_push::VapidWebPush,
};
use tokio::net::TcpListener;

use crate::{
    config::{Config, DatabaseUrl},
    shutdown,
};

/// Absolute lifetime of a login session.
const SESSION_TTL: time::Duration = time::Duration::days(30);

/// Apply pending database migrations, then return.
pub async fn migrate(database_url: &DatabaseUrl) -> Result<(), AppError> {
    let pool = postgres::connect(database_url.expose(), 2).await?;
    postgres::migrate(&pool).await?;
    pool.close().await;
    Ok(())
}

pub async fn run(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    let pool = postgres::connect(config.database_url.expose(), config.db_max_connections).await?;
    // Search works without its trigram index but is slower on large histories, so say so
    // at startup instead of failing silently.
    match postgres::search_index_present(&pool).await {
        Ok(true) => {}
        Ok(false) => tracing::warn!(
            "message search index is missing: searches work but are slower on large histories; an administrator can create it (see docs/DEPLOYMENT.md)"
        ),
        Err(error) => tracing::warn!(%error, "could not check for the message search index"),
    }
    let (event_sender, _) = tokio::sync::broadcast::channel(512);

    let users = Arc::new(PgUserRepository::new(pool.clone()));
    let auth = AuthService::new(
        users.clone(),
        Arc::new(PgSessionRepository::new(pool.clone())),
        Arc::new(Argon2Hasher::new()?),
        Arc::new(OsTokenService),
        Arc::new(SystemClock),
        Arc::new(PgRateLimiter::new(pool.clone())),
        AuthConfig {
            registration: config.registration,
            session_ttl: SESSION_TTL,
            rate_limits: config.rate_limits,
        },
    )
    .with_session_lifecycle(SessionLifecycle {
        idle_timeout: config.session_idle_timeout,
        ..SessionLifecycle::default()
    })
    .with_instance_admins(config.admin_user_ids.iter().copied());
    let auth = if let Some(email) = config.email.as_ref() {
        auth.with_email_delivery(
            Arc::new(rustchat_infrastructure::email::SmtpEmailDelivery::new(
                &email.host,
                email.port,
                email.username.as_deref(),
                email.password.as_deref(),
                &email.from,
            )?),
            email.public_url.clone(),
        )
    } else {
        auth
    };
    // Without an encryption key the server cannot protect TOTP secrets, so MFA stays off.
    let auth = match config.mfa.as_ref() {
        Some(mfa) => auth.with_mfa(
            Arc::new(PgMfaRepository::new(pool.clone())),
            Arc::new(AesGcmTotpEngine::new(mfa.key.bytes(), mfa.issuer.clone())),
        ),
        None => auth,
    };
    let conversations = Arc::new(ConversationService::new(
        users,
        Arc::new(PgConversationRepository::new(pool.clone())),
        ConversationConfig {
            max_members: config.group_member_limit,
            max_page_size: 100,
        },
    ));
    let private_duplicate_limit = match std::env::var("RUSTCHAT_PRIVATE_DUPLICATE_LIMIT") {
        Ok(value) if !value.trim().is_empty() => value
            .parse::<u32>()
            .ok()
            .filter(|limit| *limit <= 100)
            .ok_or("RUSTCHAT_PRIVATE_DUPLICATE_LIMIT must be between 0 and 100")?,
        _ => 0,
    };
    let messages = Arc::new(MessageService::new(
        Arc::new(
            PgMessageRepository::new(pool.clone())
                .with_private_duplicate_limit(private_duplicate_limit),
        ),
        MessageConfig { max_page_size: 100 },
    ));
    let communities = Arc::new(CommunityService::new(
        Arc::new(PgCommunityRepository::new(pool.clone())),
        Arc::new(OsTokenService),
        Arc::new(SystemClock),
        CommunityServiceConfig {
            max_invite_ttl: time::Duration::days(30),
        },
    ));
    let (typing_sender, _) = tokio::sync::broadcast::channel(256);
    let (read_cursor_sender, _) = tokio::sync::broadcast::channel(256);
    let (reaction_sender, _) = tokio::sync::broadcast::channel(256);
    let (delivery_cursor_sender, _) = tokio::sync::broadcast::channel(256);
    let (presence_sender, _) = tokio::sync::broadcast::channel(256);
    let (community_sender, _) = tokio::sync::broadcast::channel(256);
    let (notification_sender, _) = tokio::sync::broadcast::channel(512);
    // Several instances can share one database: events, outbox dispatch and presence
    // coordinate through it. A random id tells an instance's own events apart.
    let instance_id = uuid::Uuid::now_v7();
    let events = AppEvents {
        messages: event_sender.clone(),
        typing: typing_sender,
        read_cursors: read_cursor_sender,
        reactions: reaction_sender,
        pins: tokio::sync::broadcast::channel(256).0,
        delivery_cursors: delivery_cursor_sender,
        presence: presence_sender,
        community: community_sender,
    };
    let outbox = Arc::new(PgOutboxRepository::new(pool.clone()));
    let (resync_sender, _) = tokio::sync::broadcast::channel(16);
    let bus = PgEventBus::start(
        pool.clone(),
        instance_id,
        cluster::remote_event_handler(events.clone(), outbox.clone(), notification_sender.clone()),
        cluster::gap_handler(resync_sender.clone()),
    );
    let presence_store = Arc::new(PgPresenceStore::new(pool.clone(), instance_id));
    let notifications =
        NotificationService::new(Arc::new(PgNotificationRepository::new(pool.clone())));
    let notifications = if let Some(push) = config.web_push.as_ref() {
        Arc::new(notifications.with_push_delivery(Arc::new(VapidWebPush::new(
            push.public_key.clone(),
            push.private_key_pem.clone(),
            push.subject.clone(),
        )?)))
    } else {
        Arc::new(notifications)
    };

    let state = AppState::new(
        Arc::new(auth),
        conversations,
        messages,
        communities,
        events,
        HttpConfig {
            allowed_origins: config.allowed_origins,
            cookie_secure: config.cookie_secure,
            session_ttl: SESSION_TTL,
            client_ip: config.client_ip,
        },
    )
    .with_social(Arc::new(SocialService::new(Arc::new(
        PgSocialRepository::new(pool.clone()),
    ))))
    .with_notifications(notifications)
    .with_notification_events(notification_sender)
    // General API budgets are per server process (in memory, bounded); the stricter
    // authentication limits above are shared through PostgreSQL.
    .with_cluster(bus.clone(), presence_store.clone(), resync_sender)
    .with_api_rate_limiter(Arc::new(ApiRateLimiter::new(
        Arc::new(InMemoryRateLimiter::new()),
        Arc::new(SystemClock),
        config.api_rate_limits,
    )))
    .with_readiness_probe({
        let pool = pool.clone();
        move || {
            let pool = pool.clone();
            async move { postgres::ready(&pool).await }
        }
    });
    let outgoing_webhooks = match std::env::var("RUSTCHAT_OUTGOING_WEBHOOK_KEY") {
        Ok(value) if !value.trim().is_empty() => {
            let value = value.trim();
            if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(
                    "RUSTCHAT_OUTGOING_WEBHOOK_KEY must be 64 hexadecimal characters".into(),
                );
            }
            let mut key = [0u8; 32];
            for (index, byte) in key.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)?;
            }
            Some(Arc::new(PgOutgoingWebhooks::new(pool.clone(), key)))
        }
        _ => None,
    };
    let state = match outgoing_webhooks.as_ref() {
        Some(service) => state.with_outgoing_webhooks(service.clone()),
        None => state,
    };
    let state = match config.livekit.as_ref() {
        Some(livekit) => state.with_voice(VoiceConfig {
            url: livekit.url.clone(),
            api_key: livekit.api_key.clone(),
            api_secret: livekit.api_secret.clone(),
        }),
        None => state,
    };
    let state = state
        .with_video_enabled(config.video_enabled)
        .with_video_limit(config.video_limit);
    let state = match config.livekit.as_ref() {
        Some(livekit) => state.with_voice_rooms(Arc::new(LiveKitRooms::new(
            &livekit.api_url,
            &livekit.api_key,
            &livekit.api_secret,
        )?)),
        None => state,
    };
    let storage_client = config.object_storage.as_ref().map(|storage| {
        Arc::new(S3AttachmentStorage::new(
            &storage.endpoint,
            &storage.region,
            &storage.access_key,
            &storage.secret_key,
            &storage.bucket,
        ))
    });
    let state = match storage_client.as_ref() {
        Some(storage) => state.with_storage_probe({
            let storage = storage.clone();
            move || {
                let storage = storage.clone();
                async move { storage.bucket_ready().await }
            }
        }),
        None => state,
    };
    let attachment_service = storage_client.as_ref().map(|storage| {
        let service = AttachmentService::new(
            Arc::new(PgAttachmentRepository::new(pool.clone())),
            storage.clone(),
            AttachmentConfig {
                max_file_bytes: config.attachment_max_file_bytes,
                quota_bytes: config.attachment_quota_bytes,
            },
        );
        match config.malware_scanner.as_ref() {
            Some(scanner) => {
                tracing::info!(address = %scanner.address, "attachment malware scanning enabled");
                Arc::new(service.with_scanner(Arc::new(ClamAvScanner::new(
                    scanner.address.clone(),
                    scanner.timeout,
                ))))
            }
            None => {
                tracing::warn!(
                    "attachment malware scanning is not configured; uploads are not scanned"
                );
                Arc::new(service)
            }
        }
    });
    let state = match attachment_service.as_ref() {
        Some(service) => state.with_attachments(service.clone()),
        None => state,
    };

    let listener = TcpListener::bind(config.bind_addr).await?;
    tracing::info!(addr = %listener.local_addr()?, "rustchat server listening");
    // Connection info exposes the peer address used for rate limiting.
    // Claimed with a lease, so instances sharing the database each dispatch different events.
    let publisher = cluster::spawn_outbox_dispatcher(outbox, event_sender, bus);
    let heartbeat = cluster::spawn_presence_heartbeat(presence_store);
    let missed_calls = rustchat_http::spawn_missed_call_dispatcher(state.clone());
    let outgoing_dispatcher = outgoing_webhooks.map(|service| service.spawn());
    let attachment_cleanup = attachment_service.map(spawn_attachment_cleanup);
    let spam_edit_cleanup = spawn_spam_edit_cleanup(PgMessageRepository::new(pool.clone()));
    let report_evidence_cleanup =
        spawn_report_evidence_cleanup(PgCommunityRepository::new(pool.clone()));
    let serve_result = axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown::signal())
    .await;
    publisher.abort();
    heartbeat.abort();
    missed_calls.abort();
    if let Some(dispatcher) = outgoing_dispatcher {
        dispatcher.abort();
    }
    spam_edit_cleanup.abort();
    report_evidence_cleanup.abort();
    if let Some(cleanup) = attachment_cleanup {
        cleanup.abort();
    }
    serve_result?;
    Ok(())
}

fn spawn_report_evidence_cleanup(repository: PgCommunityRepository) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            for _ in 0..10 {
                match repository.cleanup_expired_report_evidence().await {
                    Ok(1000) => continue,
                    Ok(_) => break,
                    Err(error) => {
                        tracing::warn!(%error, "expired report evidence cleanup failed");
                        break;
                    }
                }
            }
        }
    })
}

fn spawn_attachment_cleanup(service: Arc<AttachmentService>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            match service.cleanup_expired_uploads().await {
                Ok(removed) if removed > 0 => {
                    tracing::info!(removed, "expired attachment uploads cleaned")
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "expired attachment cleanup pass failed"),
            }
        }
    })
}

fn spawn_spam_edit_cleanup(repository: PgMessageRepository) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            // Bound each pass while allowing a busy server to drain a backlog.
            for _ in 0..10 {
                match repository.cleanup_expired_spam_edits().await {
                    Ok(1000) => continue,
                    Ok(_) => break,
                    Err(error) => {
                        tracing::warn!(%error, "expired spam edit cleanup pass failed");
                        break;
                    }
                }
            }
        }
    })
}
