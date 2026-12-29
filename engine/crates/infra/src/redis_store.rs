//! Ephemeral Redis adapters: fail-open rate limiting and applied-event cache.
//!
//! Redis is never authoritative. All operations have short timeouts and fall
//! back to allowing the request / reading PostgreSQL on any failure.

use std::time::Duration;

use chrono::{DateTime, Utc};
use redis::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Per-operation timeout for Redis.
const REDIS_OP_TIMEOUT: Duration = Duration::from_millis(500);

/// Outcome of a rate-limit check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitDecision {
    /// Request is within the current window.
    Allowed,
    /// Request exceeded the window; retry after the given seconds.
    Limited {
        /// Whole seconds until the next 60-second window starts.
        retry_after_seconds: u64,
    },
}

/// Atomic fixed-window rate-limit increment and first-hit expiry.
const RATE_LIMIT_SCRIPT: &str = r#"
local count = redis.call('INCR', KEYS[1])
if count == 1 then
  redis.call('EXPIRE', KEYS[1], ARGV[1])
end
return count
"#;

/// TTL applied to the fixed-window counter key (covers the full minute plus slack).
const RATE_LIMIT_KEY_TTL_SECONDS: u64 = 120;

/// Cached result of an applied event. Applied replays are always HTTP 200,
/// matching the PostgreSQL ledger replay contract.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedEventResult {
    /// Canonical payload digest the cached result belongs to.
    pub digest: String,
    /// Applied response body without the `replayed` field.
    pub body: Value,
}

/// Redis client wrapper with configurable TTL and rate limit.
#[derive(Clone)]
pub struct RedisStore {
    client: Client,
    event_ttl_seconds: u64,
    rate_limit_per_minute: u64,
}

impl RedisStore {
    /// Creates a store without connecting; URL syntax errors are reported.
    pub fn new(
        redis_url: &str,
        event_ttl_seconds: u64,
        rate_limit_per_minute: u64,
    ) -> Result<Self, redis::RedisError> {
        let client = Client::open(redis_url)?;
        Ok(Self {
            client,
            event_ttl_seconds,
            rate_limit_per_minute,
        })
    }

    /// Checks and increments the fixed 60-second counter for `scope`.
    /// Fails open (returns `Allowed`) on any Redis error or timeout.
    pub async fn check_rate_limit(&self, scope: &str, now: DateTime<Utc>) -> RateLimitDecision {
        let minute = now.timestamp().div_euclid(60);
        let key = format!("fb:v1:rl:{scope}:{minute}");
        let limit = self.rate_limit_per_minute;

        let script = redis::Script::new(RATE_LIMIT_SCRIPT);
        let fut = async {
            let mut conn = self.client.get_multiplexed_async_connection().await?;
            let count: u64 = script
                .key(&key)
                .arg(RATE_LIMIT_KEY_TTL_SECONDS)
                .invoke_async(&mut conn)
                .await?;
            Ok::<u64, redis::RedisError>(count)
        };

        match tokio::time::timeout(REDIS_OP_TIMEOUT, fut).await {
            Ok(Ok(count)) => {
                if count > limit {
                    let seconds_into_minute = now.timestamp().rem_euclid(60);
                    let retry_after = (60 - seconds_into_minute).max(1) as u64;
                    RateLimitDecision::Limited {
                        retry_after_seconds: retry_after,
                    }
                } else {
                    RateLimitDecision::Allowed
                }
            }
            _ => {
                tracing::warn!("redis rate-limit check failed; failing open");
                RateLimitDecision::Allowed
            }
        }
    }

    /// Reads an applied event result only when its digest matches.
    /// Returns `None` on miss, digest mismatch, parse error, or Redis error.
    pub async fn get_event_result(
        &self,
        event_id: &str,
        expected_digest: &str,
    ) -> Option<CachedEventResult> {
        let key = format!("fb:v1:event-result:{event_id}");
        let fut = async {
            let mut conn = self.client.get_multiplexed_async_connection().await?;
            redis::cmd("GET")
                .arg(&key)
                .query_async::<Option<String>>(&mut conn)
                .await
        };

        match tokio::time::timeout(REDIS_OP_TIMEOUT, fut).await {
            Ok(Ok(Some(raw))) => match serde_json::from_str::<CachedEventResult>(&raw) {
                Ok(cached) if cached.digest == expected_digest => Some(cached),
                Ok(_) => None,
                Err(_) => {
                    tracing::warn!("redis event cache entry was malformed; using postgres");
                    None
                }
            },
            Ok(Ok(None)) => None,
            _ => None,
        }
    }

    /// Best-effort write of an applied event result after commit.
    pub async fn set_event_result(&self, event_id: &str, digest: &str, body: Value) {
        let key = format!("fb:v1:event-result:{event_id}");
        let ttl = self.event_ttl_seconds.max(1);
        let cached = CachedEventResult {
            digest: digest.to_string(),
            body,
        };
        let payload = match serde_json::to_string(&cached) {
            Ok(payload) => payload,
            Err(_) => return,
        };
        let fut = async {
            let mut conn = self.client.get_multiplexed_async_connection().await?;
            let _: String = redis::cmd("SET")
                .arg(&key)
                .arg(payload)
                .arg("EX")
                .arg(ttl)
                .query_async(&mut conn)
                .await?;
            Ok::<(), redis::RedisError>(())
        };
        if !matches!(
            tokio::time::timeout(REDIS_OP_TIMEOUT, fut).await,
            Ok(Ok(()))
        ) {
            tracing::warn!("redis event cache write failed (ignored)");
        }
    }

    /// 1-second Redis readiness probe.
    pub async fn ping(&self) -> bool {
        let fut = async {
            let mut conn = self.client.get_multiplexed_async_connection().await?;
            let pong: String = redis::cmd("PING").query_async(&mut conn).await?;
            Ok::<String, redis::RedisError>(pong)
        };
        matches!(
            tokio::time::timeout(Duration::from_secs(1), fut).await,
            Ok(Ok(pong)) if pong == "PONG"
        )
    }
}
