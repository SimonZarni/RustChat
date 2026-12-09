use super::*;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

#[test]
fn ipv4_is_counted_per_address() {
    assert_eq!(ip_bucket(ip("203.0.113.7")), "203.0.113.7");
    assert_ne!(ip_bucket(ip("203.0.113.7")), ip_bucket(ip("203.0.113.8")));
}

#[test]
fn ipv6_is_counted_per_64_prefix() {
    let a = ip_bucket(ip("2001:db8:1:2:aaaa:bbbb:cccc:dddd"));
    let b = ip_bucket(ip("2001:db8:1:2::1"));
    let other = ip_bucket(ip("2001:db8:1:3::1"));
    assert_eq!(a, b);
    assert_ne!(a, other);
    assert_eq!(a, "2001:db8:1:2::/64");
}

#[test]
fn ipv4_mapped_ipv6_shares_the_ipv4_bucket() {
    assert_eq!(
        ip_bucket(ip("::ffff:203.0.113.7")),
        ip_bucket(ip("203.0.113.7"))
    );
}

#[test]
fn username_keys_are_case_folded_and_bounded() {
    assert_eq!(login_user_key("Alice"), login_user_key("aLiCe"));
    let long = login_user_key(&"x".repeat(10_000));
    assert!(long.len() < 100, "key must stay small: {}", long.len());
}

use crate::testing::{FakeClock, FakeLimiter};

fn api_limiter(config: ApiRateLimitConfig) -> (ApiRateLimiter, Arc<FakeClock>) {
    let clock = Arc::new(FakeClock::new(OffsetDateTime::UNIX_EPOCH));
    let limiter = ApiRateLimiter::new(Arc::new(FakeLimiter::default()), clock.clone(), config);
    (limiter, clock)
}

fn tight(max: u32) -> ApiRateLimitConfig {
    let rule = RateLimitRule {
        max,
        window: Duration::minutes(1),
    };
    ApiRateLimitConfig {
        reads_per_user: rule,
        writes_per_user: rule,
        messages_per_user: rule,
        creations_per_user: rule,
        unauthenticated_per_ip: rule,
    }
}

#[tokio::test]
async fn a_class_budget_is_spent_per_user_and_does_not_affect_other_classes_or_users() {
    let (limiter, _) = api_limiter(tight(2));
    let (alice, bob) = (UserId::new(), UserId::new());

    for _ in 0..2 {
        limiter
            .enforce_user(alice, ApiOperation::SendMessage)
            .await
            .unwrap();
    }
    assert!(matches!(
        limiter.enforce_user(alice, ApiOperation::SendMessage).await,
        Err(AppError::RateLimited { retry_after_secs }) if retry_after_secs >= 1
    ));
    // Other classes and other users are unaffected.
    limiter
        .enforce_user(alice, ApiOperation::Read)
        .await
        .unwrap();
    limiter
        .enforce_user(alice, ApiOperation::Create)
        .await
        .unwrap();
    limiter
        .enforce_user(bob, ApiOperation::SendMessage)
        .await
        .unwrap();
}

#[tokio::test]
async fn unauthenticated_requests_are_counted_per_network() {
    let (limiter, _) = api_limiter(tight(1));
    limiter
        .enforce_unauthenticated(ip("203.0.113.7"))
        .await
        .unwrap();
    assert!(matches!(
        limiter.enforce_unauthenticated(ip("203.0.113.7")).await,
        Err(AppError::RateLimited { .. })
    ));
    limiter
        .enforce_unauthenticated(ip("203.0.113.8"))
        .await
        .unwrap();
}

#[test]
fn defaults_are_generous_for_people_and_strict_for_creation() {
    let config = ApiRateLimitConfig::default();
    assert!(config.reads_per_user.max > config.writes_per_user.max);
    assert!(config.writes_per_user.max > config.messages_per_user.max);
    assert!(config.creations_per_user.window > config.messages_per_user.window);
}

#[test]
fn key_namespaces_do_not_collide() {
    assert_ne!(login_ip_key(ip("1.2.3.4")), register_ip_key(ip("1.2.3.4")));
}
