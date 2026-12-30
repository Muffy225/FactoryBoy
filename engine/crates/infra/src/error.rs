//! API error shape shared by the infrastructure and HTTP layers.
//!
//! Every error response uses `{"error":{"code","message","details"}}`.
//! Details never include secrets or raw connection strings.

use serde_json::{json, Value};

/// Error returned by infrastructure commands, mapping directly to HTTP.
#[derive(Debug, Clone)]
pub struct ApiError {
    /// HTTP status code.
    pub status: u16,
    /// Stable snake_case error code.
    pub code: &'static str,
    /// Safe human-readable message.
    pub message: String,
    /// JSON object with structured details.
    pub details: Value,
}

impl ApiError {
    /// Builds an error from its parts; details are forced to a JSON object.
    pub fn new(status: u16, code: &'static str, message: impl Into<String>, details: Value) -> Self {
        let details = if details.is_object() {
            details
        } else {
            json!({})
        };
        Self {
            status,
            code,
            message: message.into(),
            details,
        }
    }

    /// 400 `invalid_request`.
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(400, "invalid_request", message, json!({}))
    }

    /// 401 `unauthenticated`; the caller must present a valid bearer token.
    pub fn unauthenticated() -> Self {
        Self::new(
            401,
            "unauthenticated",
            "missing, invalid, or revoked bearer token",
            json!({}),
        )
    }

    /// 403 `forbidden`; the authenticated principal lacks the required grant.
    pub fn forbidden(message: impl Into<String>, details: Value) -> Self {
        Self::new(403, "forbidden", message, details)
    }

    /// 403 `forbidden` with empty details.
    pub fn forbidden_simple(message: impl Into<String>) -> Self {
        Self::new(403, "forbidden", message, json!({}))
    }

    /// 404 `not_found`.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, "not_found", message, json!({}))
    }

    /// 409 `qr_code_conflict`.
    pub fn qr_code_conflict(qr_code: &str) -> Self {
        Self::new(
            409,
            "qr_code_conflict",
            "qr_code already exists in this factory",
            json!({ "qr_code": qr_code }),
        )
    }

    /// 409 `event_id_conflict`.
    pub fn event_id_conflict(event_id: &str) -> Self {
        Self::new(
            409,
            "event_id_conflict",
            "event_id was already used with a different payload",
            json!({ "event_id": event_id }),
        )
    }

    /// 409 `source_submission_conflict`: a creation event for this factory
    /// already references the same source submission under a different event_id.
    pub fn source_submission_conflict(source_submission_id: &str) -> Self {
        Self::new(
            409,
            "source_submission_conflict",
            "source_submission_id was already used to create a ticket in this factory",
            json!({ "source_submission_id": source_submission_id }),
        )
    }

    /// 409 `recipient_conflict`: this purpose/destination pair already has a
    /// recipient row in this factory.
    pub fn recipient_conflict(purpose: &str, destination: &str) -> Self {
        Self::new(
            409,
            "recipient_conflict",
            "destination already has a recipient row for this purpose in this factory",
            json!({ "purpose": purpose, "destination": destination }),
        )
    }

    /// 409 `holiday_conflict`: this date is already a holiday in this factory.
    pub fn holiday_conflict(holiday_date: &str) -> Self {
        Self::new(
            409,
            "holiday_conflict",
            "holiday_date already exists in this factory",
            json!({ "holiday_date": holiday_date }),
        )
    }

    /// 409 `pm_item_conflict`: a PM item was already completed.
    pub fn pm_item_conflict(pm_item_id: &str) -> Self {
        Self::new(
            409,
            "pm_item_conflict",
            "PM item is already complete",
            json!({ "pm_item_id": pm_item_id }),
        )
    }

    /// 409 `dispatch_conflict`: a dispatch outcome was recorded for a row
    /// that is not currently leased (`claimed`) to the caller.
    pub fn dispatch_conflict(outbox_id: &str) -> Self {
        Self::new(
            409,
            "dispatch_conflict",
            "notification is not in the claimed state",
            json!({ "outbox_id": outbox_id }),
        )
    }

    /// 503 `dependency_unavailable`.
    pub fn dependency_unavailable(component: &str) -> Self {
        Self::new(
            503,
            "dependency_unavailable",
            "a required dependency is unavailable",
            json!({ "component": component }),
        )
    }

    /// 500 `internal_error`; underlying details are logged, never returned.
    pub fn internal_error() -> Self {
        Self::new(500, "internal_error", "internal server error", json!({}))
    }

    /// 429 `rate_limited`.
    pub fn rate_limited(retry_after_seconds: u64) -> Self {
        Self::new(
            429,
            "rate_limited",
            "rate limit exceeded",
            json!({ "retry_after_seconds": retry_after_seconds }),
        )
    }

    /// Serializes the standard error body.
    pub fn to_json(&self) -> Value {
        json!({
            "error": {
                "code": self.code,
                "message": self.message,
                "details": self.details
            }
        })
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.status, self.code, self.message)
    }
}

impl std::error::Error for ApiError {}

/// Maps a SQLx error to a safe API error while logging diagnostics server-side.
pub fn map_sqlx_error(context: &str, err: sqlx::Error) -> ApiError {
    use sqlx::Error;
    match &err {
        Error::PoolTimedOut | Error::PoolClosed | Error::Io(_) | Error::Tls(_) | Error::Protocol(_) => {
            tracing::error!(context, error = %err, "postgres unavailable");
            ApiError::dependency_unavailable("postgres")
        }
        _ => {
            tracing::error!(context, error = %err, "postgres error");
            ApiError::internal_error()
        }
    }
}

/// Returns true when a SQLx error is a PostgreSQL unique violation (`23505`).
pub fn is_unique_violation(err: &sqlx::Error) -> bool {
    match err {
        sqlx::Error::Database(db_err) => db_err.code().as_deref() == Some("23505"),
        _ => false,
    }
}

/// Returns the constraint or unique-index name for a PostgreSQL unique
/// violation (`23505`), or `None` for other errors.
pub fn unique_violation_constraint(err: &sqlx::Error) -> Option<&str> {
    match err {
        sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("23505") => {
            db_err.constraint()
        }
        _ => None,
    }
}
