//! Environment configuration for the local prototype API.
//!
//! Only `DATABASE_URL` is required. Values are never logged.

/// Default HTTP bind address.
pub const DEFAULT_HTTP_ADDR: &str = "127.0.0.1:8080";
/// Default Redis URL.
pub const DEFAULT_REDIS_URL: &str = "redis://127.0.0.1:6379/";
/// Default MongoDB URI.
pub const DEFAULT_MONGODB_URI: &str = "mongodb://127.0.0.1:27017";
/// Default MongoDB database name.
pub const DEFAULT_MONGODB_DATABASE: &str = "factoryboy";
/// Default rate limit per scope per 60-second window.
pub const DEFAULT_RATE_LIMIT_PER_MINUTE: u64 = 120;
/// Default Redis applied-event cache TTL.
pub const DEFAULT_EVENT_CACHE_TTL_SECONDS: u64 = 300;
/// Default projection worker poll interval.
pub const DEFAULT_PROJECTION_POLL_MS: u64 = 500;
/// Default escalation scheduler poll interval (single-instance pilot worker).
pub const DEFAULT_ESCALATION_POLL_MS: u64 = 60_000;
/// Default owner-summary delivery scheduler poll interval.
pub const DEFAULT_SUMMARY_POLL_MS: u64 = 60_000;

/// Parsed runtime configuration.
#[derive(Debug, Clone)]
pub struct Config {
    /// Required PostgreSQL URL.
    pub database_url: String,
    /// Ephemeral Redis URL.
    pub redis_url: String,
    /// MongoDB connection URI.
    pub mongodb_uri: String,
    /// MongoDB database for the timeline projection.
    pub mongodb_database: String,
    /// HTTP bind address.
    pub http_addr: String,
    /// Fixed-window rate limit per scope per minute.
    pub rate_limit_per_minute: u64,
    /// TTL for cached applied event results.
    pub event_cache_ttl_seconds: u64,
    /// Projection worker polling interval in milliseconds.
    pub projection_poll_ms: u64,
    /// Escalation scheduler polling interval in milliseconds.
    pub escalation_poll_ms: u64,
    /// Owner-summary delivery scheduler polling interval in milliseconds.
    pub summary_poll_ms: u64,
    /// Optional local bootstrap secret for the one-time admin provisioning
    /// endpoint. Unset disables bootstrap; values must be at least 16 chars.
    pub bootstrap_token: Option<String>,
}

fn var_nonempty(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(raw) if !raw.trim().is_empty() => Some(raw.trim().to_string()),
        _ => None,
    }
}

fn optional_string(name: &str, default: &str) -> String {
    var_nonempty(name).unwrap_or_else(|| default.to_string())
}

fn positive_u64(name: &str, default: u64) -> Result<u64, String> {
    match var_nonempty(name) {
        None => Ok(default),
        Some(raw) => {
            let value: u64 = raw
                .parse()
                .map_err(|_| format!("{name} must be a positive integer"))?;
            if value == 0 {
                return Err(format!("{name} must be a positive integer"));
            }
            Ok(value)
        }
    }
}

impl Config {
    /// Parses configuration from the process environment.
    pub fn from_env() -> Result<Self, String> {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(value) if !value.trim().is_empty() => value,
            _ => return Err("DATABASE_URL must be set".to_string()),
        };
        let bootstrap_token = var_nonempty("FB_BOOTSTRAP_TOKEN");
        if let Some(token) = &bootstrap_token {
            if token.chars().count() < 16 {
                return Err("FB_BOOTSTRAP_TOKEN must be at least 16 characters when set".to_string());
            }
        }
        Ok(Self {
            database_url,
            redis_url: optional_string("REDIS_URL", DEFAULT_REDIS_URL),
            mongodb_uri: optional_string("MONGODB_URI", DEFAULT_MONGODB_URI),
            mongodb_database: optional_string("MONGODB_DATABASE", DEFAULT_MONGODB_DATABASE),
            http_addr: optional_string("FB_HTTP_ADDR", DEFAULT_HTTP_ADDR),
            rate_limit_per_minute: positive_u64(
                "FB_RATE_LIMIT_PER_MINUTE",
                DEFAULT_RATE_LIMIT_PER_MINUTE,
            )?,
            event_cache_ttl_seconds: positive_u64(
                "FB_EVENT_CACHE_TTL_SECONDS",
                DEFAULT_EVENT_CACHE_TTL_SECONDS,
            )?,
            projection_poll_ms: positive_u64("FB_PROJECTION_POLL_MS", DEFAULT_PROJECTION_POLL_MS)?,
            escalation_poll_ms: positive_u64("FB_ESCALATION_POLL_MS", DEFAULT_ESCALATION_POLL_MS)?,
            summary_poll_ms: positive_u64("FB_SUMMARY_POLL_MS", DEFAULT_SUMMARY_POLL_MS)?,
            bootstrap_token,
        })
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            database_url: String::new(),
            redis_url: DEFAULT_REDIS_URL.to_string(),
            mongodb_uri: DEFAULT_MONGODB_URI.to_string(),
            mongodb_database: DEFAULT_MONGODB_DATABASE.to_string(),
            http_addr: DEFAULT_HTTP_ADDR.to_string(),
            rate_limit_per_minute: DEFAULT_RATE_LIMIT_PER_MINUTE,
            event_cache_ttl_seconds: DEFAULT_EVENT_CACHE_TTL_SECONDS,
            projection_poll_ms: DEFAULT_PROJECTION_POLL_MS,
            escalation_poll_ms: DEFAULT_ESCALATION_POLL_MS,
            summary_poll_ms: DEFAULT_SUMMARY_POLL_MS,
            bootstrap_token: None,
        }
    }
}
