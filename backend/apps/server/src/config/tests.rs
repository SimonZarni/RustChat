use super::*;
use std::collections::HashMap;

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |key| map.get(key).cloned()
}

const BASE: [(&str, &str); 2] = [
    ("DATABASE_URL", "postgres://u:secret@localhost/db"),
    ("RUSTCHAT_ALLOWED_ORIGINS", "https://chat.example.com"),
];

fn with(extra: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let mut pairs = BASE.to_vec();
    pairs.extend_from_slice(extra);
    Config::from_lookup(env(&pairs))
}

#[test]
fn defaults_are_restrictive() {
    let config = with(&[]).unwrap();
    assert_eq!(config.bind_addr, "127.0.0.1:8080".parse().unwrap());
    assert_eq!(config.registration, RegistrationPolicy::Open);
    assert!(config.admin_user_ids.is_empty());
    assert!(config.cookie_secure);
    assert_eq!(config.db_max_connections, 10);
    assert_eq!(config.client_ip, ClientIpSource::Peer);
    assert_eq!(config.group_member_limit, 100);
    assert_eq!(config.rate_limits, RateLimitConfig::default());
    assert!(config.email.is_none());
    assert!(config.object_storage.is_none());
}

#[test]
fn object_storage_is_optional_but_must_be_fully_configured() {
    let configured = with(&[
        ("RUSTCHAT_S3_ENDPOINT", "https://objects.example.test"),
        ("RUSTCHAT_S3_REGION", "garage"),
        ("RUSTCHAT_S3_BUCKET", "rustchat"),
        ("RUSTCHAT_S3_ACCESS_KEY_ID", "key"),
        ("RUSTCHAT_S3_SECRET_ACCESS_KEY", "secret"),
    ])
    .unwrap();
    assert_eq!(configured.object_storage.unwrap().bucket, "rustchat");
    assert_eq!(
        with(&[("RUSTCHAT_S3_BUCKET", "rustchat")]).unwrap_err(),
        ConfigError::IncompleteObjectStorageConfig
    );
}

#[test]
fn malware_scanner_is_optional_validated_and_needs_object_storage() {
    const S3: [(&str, &str); 5] = [
        ("RUSTCHAT_S3_ENDPOINT", "https://objects.example.test"),
        ("RUSTCHAT_S3_REGION", "garage"),
        ("RUSTCHAT_S3_BUCKET", "rustchat"),
        ("RUSTCHAT_S3_ACCESS_KEY_ID", "key"),
        ("RUSTCHAT_S3_SECRET_ACCESS_KEY", "secret"),
    ];
    assert!(with(&[]).unwrap().malware_scanner.is_none());
    let with_s3 = |extra: &[(&str, &str)]| {
        let mut pairs = S3.to_vec();
        pairs.extend_from_slice(extra);
        with(&pairs)
    };
    let scanner = with_s3(&[("RUSTCHAT_CLAMAV_ADDR", "clamav:3310")])
        .unwrap()
        .malware_scanner
        .unwrap();
    assert_eq!(scanner.address, "clamav:3310");
    assert_eq!(scanner.timeout, std::time::Duration::from_secs(60));
    for bad in ["clamav", "clamav:0", "clamav:abc", ":3310", "a/b:3310"] {
        assert_eq!(
            with_s3(&[("RUSTCHAT_CLAMAV_ADDR", bad)]).unwrap_err(),
            ConfigError::InvalidMalwareScanner,
            "{bad}"
        );
    }
    assert_eq!(
        with_s3(&[
            ("RUSTCHAT_CLAMAV_ADDR", "clamav:3310"),
            ("RUSTCHAT_CLAMAV_TIMEOUT_SECS", "0"),
        ])
        .unwrap_err(),
        ConfigError::InvalidMalwareScanner
    );
    assert_eq!(
        with(&[("RUSTCHAT_CLAMAV_ADDR", "clamav:3310")]).unwrap_err(),
        ConfigError::InvalidMalwareScanner
    );
}

#[test]
fn smtp_settings_are_optional_complete_and_redacted() {
    let email_config = with(&[
        ("RUSTCHAT_SMTP_HOST", "smtp.example.test"),
        ("RUSTCHAT_SMTP_USERNAME", "mailer"),
        ("RUSTCHAT_SMTP_PASSWORD", "smtp-secret"),
        ("RUSTCHAT_EMAIL_FROM", "RustChat <chat@example.test>"),
        ("RUSTCHAT_PUBLIC_URL", "https://chat.example.test"),
    ])
    .unwrap()
    .email
    .unwrap();
    let debug = format!("{email_config:?}");
    assert!(debug.contains("smtp.example.test"));
    assert!(!debug.contains("smtp-secret"));
    assert!(!debug.contains("mailer"));
    assert_eq!(email_config.port, 465);
    assert_eq!(
        with(&[("RUSTCHAT_SMTP_HOST", "smtp.example.test")]).unwrap_err(),
        ConfigError::IncompleteEmailConfig
    );
}

#[test]
fn trusted_proxy_hops_select_the_client_ip_source() {
    let source = |value: &str| with(&[("RUSTCHAT_TRUSTED_PROXY_HOPS", value)]).map(|c| c.client_ip);
    assert_eq!(source("0").unwrap(), ClientIpSource::Peer);
    assert_eq!(
        source("1").unwrap(),
        ClientIpSource::ForwardedFor {
            trusted_hops: NonZeroUsize::new(1).unwrap()
        }
    );
    assert_eq!(
        source("-1").unwrap_err(),
        ConfigError::InvalidTrustedProxyHops
    );
    assert_eq!(
        source("one").unwrap_err(),
        ConfigError::InvalidTrustedProxyHops
    );
}

#[test]
fn reads_overrides() {
    let config = with(&[
        ("RUSTCHAT_BIND", "0.0.0.0:9000"),
        ("RUSTCHAT_REGISTRATION", "closed"),
        ("RUSTCHAT_COOKIE_SECURE", "false"),
        ("RUSTCHAT_DB_MAX_CONNECTIONS", "3"),
        ("RUSTCHAT_GROUP_MEMBER_LIMIT", "64"),
        ("RUSTCHAT_LOGIN_PER_IP_LIMIT", "24"),
        ("RUSTCHAT_LOGIN_PER_USERNAME_LIMIT", "8"),
        ("RUSTCHAT_REGISTER_PER_IP_LIMIT", "4"),
        (
            "RUSTCHAT_ADMIN_USER_IDS",
            "00000000-0000-0000-0000-000000000001",
        ),
        (
            "RUSTCHAT_ALLOWED_ORIGINS",
            "http://localhost:5173, https://a.test",
        ),
    ])
    .unwrap();
    assert_eq!(config.bind_addr, "0.0.0.0:9000".parse().unwrap());
    assert_eq!(config.registration, RegistrationPolicy::Closed);
    assert!(!config.cookie_secure);
    assert_eq!(config.db_max_connections, 3);
    assert_eq!(config.group_member_limit, 64);
    assert_eq!(config.rate_limits.login_per_ip.max, 24);
    assert_eq!(config.rate_limits.login_failures_per_user.max, 8);
    assert_eq!(config.rate_limits.register_per_ip.max, 4);
    assert!(
        config
            .admin_user_ids
            .contains(&UserId::from_uuid(Uuid::from_u128(1)))
    );
    assert_eq!(
        config.allowed_origins,
        ["http://localhost:5173", "https://a.test"]
    );
}

#[test]
fn administrator_ids_must_be_uuids() {
    assert_eq!(
        with(&[("RUSTCHAT_ADMIN_USER_IDS", "not-a-uuid")]).unwrap_err(),
        ConfigError::InvalidAdminUserIds
    );
}

#[test]
fn rejects_invalid_values() {
    let cases: [(&str, &str, ConfigError); 6] = [
        ("RUSTCHAT_BIND", "nope", ConfigError::InvalidBindAddr),
        (
            "RUSTCHAT_REGISTRATION",
            "invite",
            ConfigError::InvalidRegistration,
        ),
        (
            "RUSTCHAT_COOKIE_SECURE",
            "yes",
            ConfigError::InvalidCookieSecure,
        ),
        (
            "RUSTCHAT_DB_MAX_CONNECTIONS",
            "0",
            ConfigError::InvalidDbMaxConnections,
        ),
        (
            "RUSTCHAT_DB_MAX_CONNECTIONS",
            "many",
            ConfigError::InvalidDbMaxConnections,
        ),
        (
            "RUSTCHAT_ALLOWED_ORIGINS",
            "https://a.test/path",
            ConfigError::InvalidAllowedOrigin,
        ),
    ];
    for (key, value, expected) in cases {
        assert_eq!(
            with(&[(key, value)]).unwrap_err(),
            expected,
            "{key}={value}"
        );
    }
    for bad in ["a.test", "ftp://a.test", "https://", "https://a.test/", "*"] {
        assert_eq!(
            with(&[("RUSTCHAT_ALLOWED_ORIGINS", bad)]).unwrap_err(),
            ConfigError::InvalidAllowedOrigin,
            "{bad}"
        );
    }
}

#[test]
fn requires_database_url_and_allowed_origins() {
    let no_db = Config::from_lookup(env(&[("RUSTCHAT_ALLOWED_ORIGINS", "https://a.test")]));
    assert_eq!(no_db.unwrap_err(), ConfigError::MissingDatabaseUrl);
    let no_origins = Config::from_lookup(env(&[("DATABASE_URL", "postgres://x")]));
    assert_eq!(no_origins.unwrap_err(), ConfigError::MissingAllowedOrigins);
    let blank = with(&[("RUSTCHAT_ALLOWED_ORIGINS", " , ")]);
    assert_eq!(blank.unwrap_err(), ConfigError::MissingAllowedOrigins);
}

#[test]
fn api_rate_limits_default_and_are_configurable_within_bounds() {
    let defaults = with(&[]).unwrap().api_rate_limits;
    assert_eq!(defaults, ApiRateLimitConfig::default());
    let tuned = with(&[
        ("RUSTCHAT_API_READ_LIMIT", "900"),
        ("RUSTCHAT_API_WRITE_LIMIT", "200"),
        ("RUSTCHAT_MESSAGE_SEND_LIMIT", "90"),
        ("RUSTCHAT_CREATE_LIMIT", "50"),
        ("RUSTCHAT_UNAUTHENTICATED_LIMIT", "10"),
    ])
    .unwrap()
    .api_rate_limits;
    assert_eq!(tuned.reads_per_user.max, 900);
    assert_eq!(tuned.writes_per_user.max, 200);
    assert_eq!(tuned.messages_per_user.max, 90);
    assert_eq!(tuned.creations_per_user.max, 50);
    assert_eq!(tuned.unauthenticated_per_ip.max, 10);
    // Windows are fixed, as for the authentication limits.
    assert_eq!(
        tuned.messages_per_user.window,
        defaults.messages_per_user.window
    );
    for key in [
        "RUSTCHAT_API_READ_LIMIT",
        "RUSTCHAT_API_WRITE_LIMIT",
        "RUSTCHAT_MESSAGE_SEND_LIMIT",
        "RUSTCHAT_CREATE_LIMIT",
        "RUSTCHAT_UNAUTHENTICATED_LIMIT",
    ] {
        for value in ["0", "100001", "lots"] {
            assert_eq!(
                with(&[(key, value)]).unwrap_err(),
                ConfigError::InvalidRateLimit,
                "{key}={value}"
            );
        }
    }
}

#[test]
fn mfa_is_off_without_a_key_and_validates_the_key_and_issuer() {
    assert_eq!(with(&[]).unwrap().mfa, None);
    assert_eq!(
        with(&[("RUSTCHAT_MFA_ENCRYPTION_KEY", "  ")]).unwrap().mfa,
        None
    );

    let key = "00".repeat(31) + "ff";
    let config = with(&[("RUSTCHAT_MFA_ENCRYPTION_KEY", &key)]).unwrap();
    let mfa = config.mfa.expect("configured");
    assert_eq!(mfa.issuer, "RustChat");
    assert_eq!(mfa.key.bytes()[31], 0xff);
    assert_eq!(mfa.key.bytes()[0], 0);
    let named = with(&[
        ("RUSTCHAT_MFA_ENCRYPTION_KEY", &key),
        ("RUSTCHAT_MFA_ISSUER", "Acme Chat"),
    ])
    .unwrap();
    assert_eq!(named.mfa.unwrap().issuer, "Acme Chat");

    for bad in ["abc", &"zz".repeat(32), &"00".repeat(31), &"00".repeat(33)] {
        assert_eq!(
            with(&[("RUSTCHAT_MFA_ENCRYPTION_KEY", bad)]).unwrap_err(),
            ConfigError::InvalidMfaKey,
            "{bad}"
        );
    }
    for issuer in ["a:b", &"x".repeat(65)] {
        assert_eq!(
            with(&[
                ("RUSTCHAT_MFA_ENCRYPTION_KEY", &key),
                ("RUSTCHAT_MFA_ISSUER", issuer)
            ])
            .unwrap_err(),
            ConfigError::InvalidMfaIssuer
        );
    }
}

#[test]
fn the_mfa_key_never_appears_in_debug_output() {
    let key = "ab".repeat(32);
    let config = with(&[("RUSTCHAT_MFA_ENCRYPTION_KEY", &key)]).unwrap();
    let printed = format!("{config:?}");
    assert!(!printed.contains(&key), "{printed}");
    assert!(printed.contains("MfaKey(<redacted>)"));
}

#[test]
fn session_idle_timeout_defaults_and_is_bounded() {
    assert_eq!(
        with(&[]).unwrap().session_idle_timeout,
        time::Duration::days(7)
    );
    assert_eq!(
        with(&[("RUSTCHAT_SESSION_IDLE_TIMEOUT_DAYS", "30")])
            .unwrap()
            .session_idle_timeout,
        time::Duration::days(30)
    );
    for value in ["0", "31", "-1", "week"] {
        assert_eq!(
            with(&[("RUSTCHAT_SESSION_IDLE_TIMEOUT_DAYS", value)]).unwrap_err(),
            ConfigError::InvalidSessionIdleTimeout
        );
    }
}

#[test]
fn group_member_limit_is_bounded() {
    for value in ["1", "501", "many"] {
        assert_eq!(
            with(&[("RUSTCHAT_GROUP_MEMBER_LIMIT", value)]).unwrap_err(),
            ConfigError::InvalidGroupMemberLimit
        );
    }
    assert_eq!(
        with(&[("RUSTCHAT_GROUP_MEMBER_LIMIT", "2")])
            .unwrap()
            .group_member_limit,
        2
    );
    assert_eq!(
        with(&[("RUSTCHAT_GROUP_MEMBER_LIMIT", "500")])
            .unwrap()
            .group_member_limit,
        500
    );
}

#[test]
fn authentication_rate_limits_are_bounded() {
    for value in ["0", "100001", "invalid"] {
        assert_eq!(
            with(&[("RUSTCHAT_LOGIN_PER_IP_LIMIT", value)]).unwrap_err(),
            ConfigError::InvalidRateLimit
        );
    }
    assert_eq!(
        with(&[("RUSTCHAT_REGISTER_PER_IP_LIMIT", "1")])
            .unwrap()
            .rate_limits
            .register_per_ip
            .max,
        1
    );
}

#[test]
fn debug_output_never_contains_the_database_password() {
    let config = with(&[]).unwrap();
    let printed = format!("{config:?}");
    assert!(!printed.contains("secret"), "{printed}");
}

#[test]
fn video_is_off_unless_asked_for() {
    assert!(!with(&[]).unwrap().video_enabled);
    assert!(
        with(&[("RUSTCHAT_VIDEO_ENABLED", "true")])
            .unwrap()
            .video_enabled
    );
    assert_eq!(
        with(&[("RUSTCHAT_VIDEO_ENABLED", "yes")]),
        Err(ConfigError::InvalidVideoEnabled)
    );
}

#[test]
fn video_limit_has_a_default_and_bounds() {
    assert_eq!(with(&[]).unwrap().video_limit, 8);
    let chosen = with(&[("RUSTCHAT_VIDEO_MAX_STREAMS", "3")]).unwrap();
    assert_eq!(chosen.video_limit, 3);
    for refused in ["0", "51", "many"] {
        assert_eq!(
            with(&[("RUSTCHAT_VIDEO_MAX_STREAMS", refused)]),
            Err(ConfigError::InvalidVideoLimit),
            "{refused}"
        );
    }
}

#[test]
fn livekit_api_address_follows_the_public_one_unless_given() {
    let base = [
        ("RUSTCHAT_LIVEKIT_URL", "wss://voice.example.test"),
        ("RUSTCHAT_LIVEKIT_API_KEY", "key"),
        ("RUSTCHAT_LIVEKIT_API_SECRET", "a-secret-of-enough-length"),
    ];
    let derived = with(&base).unwrap().livekit.unwrap().api_url;
    assert_eq!(derived, "https://voice.example.test");
    let mut given = base.to_vec();
    given.push(("RUSTCHAT_LIVEKIT_API_URL", "http://livekit:7880/"));
    let chosen = with(&given).unwrap().livekit.unwrap().api_url;
    assert_eq!(chosen, "http://livekit:7880");
    given[3].1 = "ws://livekit:7880";
    assert_eq!(with(&given), Err(ConfigError::InvalidLiveKitApiUrl));
}
