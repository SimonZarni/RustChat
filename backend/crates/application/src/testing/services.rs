//! Fake hasher, tokens, clock, rate limiter and email.

use super::*;

#[derive(Default)]
pub struct FakeHasher {
    pub(super) dummy: Mutex<usize>,
    pub(super) real: Mutex<usize>,
}

impl FakeHasher {
    pub fn dummy_verifications(&self) -> usize {
        *self.dummy.lock().unwrap()
    }

    /// Total password work done: hashes, verifications and dummy verifications.
    pub fn password_work(&self) -> usize {
        *self.dummy.lock().unwrap() + *self.real.lock().unwrap()
    }
}

#[async_trait]
impl PasswordHasher for FakeHasher {
    async fn hash(&self, password: PlainPassword) -> Result<String, AppError> {
        *self.real.lock().unwrap() += 1;
        Ok(format!("hashed:{}", password.expose()))
    }
    async fn verify(&self, password: PlainPassword, hash: String) -> Result<bool, AppError> {
        *self.real.lock().unwrap() += 1;
        Ok(hash == format!("hashed:{}", password.expose()))
    }
    async fn verify_dummy(&self, _password: PlainPassword) -> Result<(), AppError> {
        *self.dummy.lock().unwrap() += 1;
        Ok(())
    }
}

#[derive(Default)]
pub struct FakeTokens(pub(super) Mutex<u64>);

impl TokenService for FakeTokens {
    fn generate(&self) -> NewToken {
        let mut counter = self.0.lock().unwrap();
        *counter += 1;
        let raw = format!("token-{counter}");
        let digest = self.digest(&raw);
        NewToken { raw, digest }
    }

    fn recovery_code(&self) -> String {
        let mut counter = self.0.lock().unwrap();
        *counter += 1;
        format!("rc{:02}-aaaa-bbbb-cccc", *counter)
    }

    fn digest(&self, raw: &str) -> TokenDigest {
        let mut bytes = [0u8; 32];
        for (slot, byte) in bytes.iter_mut().zip(raw.bytes()) {
            *slot = byte;
        }
        TokenDigest(bytes)
    }
}

pub struct FakeClock(pub(super) Mutex<OffsetDateTime>);

impl FakeClock {
    pub fn new(start: OffsetDateTime) -> Self {
        Self(Mutex::new(start))
    }

    pub fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> OffsetDateTime {
        *self.0.lock().unwrap()
    }
}

/// Counts events per key and ignores time; the real windowing logic is
/// tested on the infrastructure implementation.
#[derive(Default)]
pub struct FakeLimiter(pub(super) Mutex<HashMap<String, u32>>);

#[async_trait]
impl RateLimiter for FakeLimiter {
    async fn check(
        &self,
        key: &str,
        rule: RateLimitRule,
        _now: OffsetDateTime,
    ) -> Result<RateLimitDecision, AppError> {
        let counts = self.0.lock().unwrap();
        Ok(if counts.get(key).copied().unwrap_or(0) >= rule.max {
            RateLimitDecision::Limited {
                retry_after: rule.window,
            }
        } else {
            RateLimitDecision::Allowed
        })
    }

    async fn record(
        &self,
        key: &str,
        _rule: RateLimitRule,
        _now: OffsetDateTime,
    ) -> Result<(), AppError> {
        *self.0.lock().unwrap().entry(key.to_owned()).or_insert(0) += 1;
        Ok(())
    }

    async fn reset(&self, key: &str) -> Result<(), AppError> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

/// Limits high enough that tests not about rate limiting never hit them.
pub fn generous_limits() -> RateLimitConfig {
    let rule = RateLimitRule {
        max: 10_000,
        window: Duration::hours(1),
    };
    RateLimitConfig {
        login_per_ip: rule,
        login_failures_per_user: rule,
        register_per_ip: rule,
    }
}

/// Records every email the service sends.
#[derive(Default)]
pub struct FakeEmail(pub(super) Mutex<Vec<(String, String, String)>>);

impl FakeEmail {
    /// `(recipient, subject, body)` of every message sent so far.
    pub fn sent(&self) -> Vec<(String, String, String)> {
        self.0.lock().unwrap().clone()
    }

    /// The token in the most recent link sent to `recipient`.
    pub fn last_token_for(&self, recipient: &str) -> Option<String> {
        let sent = self.0.lock().unwrap();
        let (_, _, body) = sent.iter().rev().find(|(to, _, _)| to == recipient)?;
        Some(
            body.split("token=")
                .nth(1)?
                .split_whitespace()
                .next()?
                .to_owned(),
        )
    }
}

#[async_trait]
impl EmailDelivery for FakeEmail {
    async fn send(
        &self,
        recipient: &rustchat_domain::identity::EmailAddress,
        subject: &str,
        text: &str,
    ) -> Result<(), AppError> {
        self.0.lock().unwrap().push((
            recipient.as_str().to_owned(),
            subject.to_owned(),
            text.to_owned(),
        ));
        Ok(())
    }
}
