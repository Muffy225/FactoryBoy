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

/// Deployment mode selected by `FB_ENV`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeploymentEnv {
    /// Local prototype development; bootstrap token may enable the endpoint.
    Development,
    /// Production mode; the bootstrap endpoint is always disabled.
    Production,
}

impl DeploymentEnv {
    fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw {
            None => Ok(Self::Development),
            Some(value) => match value.trim() {
                "" | "development" => Ok(Self::Development),
                "production" => Ok(Self::Production),
                _ => Err("FB_ENV must be development or production".to_string()),
            },
        }
    }
}

/// Parsed runtime configuration.
#[derive(Clone)]
pub struct Config {
    /// Required PostgreSQL URL.
    pub database_url: String,
    /// Deployment mode (`FB_ENV`); defaults to development.
    pub deployment_env: DeploymentEnv,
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

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("database_url", &"<redacted>")
            .field("deployment_env", &self.deployment_env)
            .field("redis_url", &"<redacted>")
            .field("mongodb_uri", &"<redacted>")
            .field("mongodb_database", &self.mongodb_database)
            .field("http_addr", &self.http_addr)
            .field("rate_limit_per_minute", &self.rate_limit_per_minute)
            .field("event_cache_ttl_seconds", &self.event_cache_ttl_seconds)
            .field("projection_poll_ms", &self.projection_poll_ms)
            .field("escalation_poll_ms", &self.escalation_poll_ms)
            .field("summary_poll_ms", &self.summary_poll_ms)
            .field(
                "bootstrap_token",
                &self.bootstrap_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

fn nonempty<F: Fn(&str) -> Option<String>>(lookup: &F, name: &str) -> Option<String> {
    lookup(name)
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty())
}

fn optional_string<F: Fn(&str) -> Option<String>>(lookup: &F, name: &str, default: &str) -> String {
    nonempty(lookup, name).unwrap_or_else(|| default.to_string())
}

fn positive_u64<F: Fn(&str) -> Option<String>>(
    lookup: &F,
    name: &str,
    default: u64,
) -> Result<u64, String> {
    match nonempty(lookup, name) {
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
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Pure configuration parser over a lookup closure so tests never mutate
    /// the process environment.
    pub fn from_lookup<F: Fn(&str) -> Option<String>>(lookup: F) -> Result<Self, String> {
        let database_url = match lookup("DATABASE_URL") {
            Some(value) if !value.trim().is_empty() => value,
            _ => return Err("DATABASE_URL must be set".to_string()),
        };
        let deployment_env = DeploymentEnv::parse(lookup("FB_ENV").as_deref())?;
        let bootstrap_token = match nonempty(&lookup, "FB_BOOTSTRAP_TOKEN") {
            None => None,
            Some(_) if deployment_env == DeploymentEnv::Production => {
                return Err("FB_BOOTSTRAP_TOKEN must not be set when FB_ENV=production".to_string());
            }
            Some(token) => {
                if token.chars().count() < 16 {
                    return Err(
                        "FB_BOOTSTRAP_TOKEN must be at least 16 characters when set".to_string()
                    );
                }
                Some(token)
            }
        };
        Ok(Self {
            database_url,
            deployment_env,
            redis_url: optional_string(&lookup, "REDIS_URL", DEFAULT_REDIS_URL),
            mongodb_uri: optional_string(&lookup, "MONGODB_URI", DEFAULT_MONGODB_URI),
            mongodb_database: optional_string(
                &lookup,
                "MONGODB_DATABASE",
                DEFAULT_MONGODB_DATABASE,
            ),
            http_addr: optional_string(&lookup, "FB_HTTP_ADDR", DEFAULT_HTTP_ADDR),
            rate_limit_per_minute: positive_u64(
                &lookup,
                "FB_RATE_LIMIT_PER_MINUTE",
                DEFAULT_RATE_LIMIT_PER_MINUTE,
            )?,
            event_cache_ttl_seconds: positive_u64(
                &lookup,
                "FB_EVENT_CACHE_TTL_SECONDS",
                DEFAULT_EVENT_CACHE_TTL_SECONDS,
            )?,
            projection_poll_ms: positive_u64(
                &lookup,
                "FB_PROJECTION_POLL_MS",
                DEFAULT_PROJECTION_POLL_MS,
            )?,
            escalation_poll_ms: positive_u64(
                &lookup,
                "FB_ESCALATION_POLL_MS",
                DEFAULT_ESCALATION_POLL_MS,
            )?,
            summary_poll_ms: positive_u64(&lookup, "FB_SUMMARY_POLL_MS", DEFAULT_SUMMARY_POLL_MS)?,
            bootstrap_token,
        })
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            database_url: String::new(),
            deployment_env: DeploymentEnv::Development,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(vars: &[(&str, &str)]) -> Result<Config, String> {
        Config::from_lookup(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_string())
        })
    }

    const DB: &[(&str, &str)] = &[("DATABASE_URL", "postgres://test")];

    #[test]
    fn unset_fb_env_defaults_to_development() {
        let config = parse(DB).expect("valid config");
        assert_eq!(config.deployment_env, DeploymentEnv::Development);
        assert_eq!(config.bootstrap_token, None);
    }

    #[test]
    fn development_without_token_disables_bootstrap() {
        let config = parse(&[
            ("DATABASE_URL", "postgres://test"),
            ("FB_ENV", "development"),
        ])
        .expect("valid config");
        assert_eq!(config.deployment_env, DeploymentEnv::Development);
        assert_eq!(config.bootstrap_token, None);
    }

    #[test]
    fn development_short_token_is_rejected() {
        let err = parse(&[
            ("DATABASE_URL", "postgres://test"),
            ("FB_ENV", "development"),
            ("FB_BOOTSTRAP_TOKEN", "short-token"),
        ])
        .expect_err("short token must fail");
        assert!(err.contains("FB_BOOTSTRAP_TOKEN"));
    }

    #[test]
    fn development_valid_token_enables_bootstrap() {
        let config = parse(&[
            ("DATABASE_URL", "postgres://test"),
            ("FB_ENV", "development"),
            ("FB_BOOTSTRAP_TOKEN", "sixteen-chars-ok"),
        ])
        .expect("valid config");
        assert_eq!(config.deployment_env, DeploymentEnv::Development);
        assert_eq!(config.bootstrap_token.as_deref(), Some("sixteen-chars-ok"));
    }

    #[test]
    fn production_without_token_is_ok_with_bootstrap_disabled() {
        let config = parse(&[
            ("DATABASE_URL", "postgres://test"),
            ("FB_ENV", "production"),
        ])
        .expect("valid config");
        assert_eq!(config.deployment_env, DeploymentEnv::Production);
        assert_eq!(config.bootstrap_token, None);
    }

    #[test]
    fn production_empty_token_is_ok_with_bootstrap_disabled() {
        let config = parse(&[
            ("DATABASE_URL", "postgres://test"),
            ("FB_ENV", "production"),
            ("FB_BOOTSTRAP_TOKEN", ""),
        ])
        .expect("valid config");
        assert_eq!(config.deployment_env, DeploymentEnv::Production);
        assert_eq!(config.bootstrap_token, None);
    }

    #[test]
    fn production_non_empty_token_is_rejected() {
        let err = parse(&[
            ("DATABASE_URL", "postgres://test"),
            ("FB_ENV", "production"),
            ("FB_BOOTSTRAP_TOKEN", "sixteen-chars-ok"),
        ])
        .expect_err("bootstrap token must be rejected in production");
        assert!(err.contains("FB_BOOTSTRAP_TOKEN must not be set when FB_ENV=production"));
    }

    #[test]
    fn unknown_fb_env_is_rejected() {
        let err = parse(&[("DATABASE_URL", "postgres://test"), ("FB_ENV", "staging")])
            .expect_err("unknown FB_ENV must fail");
        assert_eq!(err, "FB_ENV must be development or production");
    }

    #[test]
    fn debug_redacts_secrets() {
        let config = parse(&[
            ("DATABASE_URL", "postgres://user:db-secret@host/db"),
            ("FB_BOOTSTRAP_TOKEN", "bootstrap-secret-token"),
            ("REDIS_URL", "redis://:redis-secret@host/"),
            ("MONGODB_URI", "mongodb://user:mongo-secret@host"),
        ])
        .expect("valid config");
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("db-secret"));
        assert!(!rendered.contains("bootstrap-secret-token"));
        assert!(!rendered.contains("redis-secret"));
        assert!(!rendered.contains("mongo-secret"));
        assert!(rendered.contains("bootstrap_token: Some(\"<redacted>\")"));
    }

    #[test]
    fn debug_shows_unset_bootstrap_as_none() {
        let config = parse(DB).expect("valid config");
        let rendered = format!("{config:?}");
        assert!(rendered.contains("bootstrap_token: None"));
    }
}
