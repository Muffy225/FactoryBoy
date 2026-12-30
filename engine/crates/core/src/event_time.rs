//! Event-time validation shared by creation and lifecycle transitions.
//!
//! `occurred_at` is supplied by the caller (for example an offline ODK
//! submission) and is stored on cycle rows and used for report metrics. The
//! server records its own `received_at` time. Two rules keep those timestamps
//! usable: events may not be dated more than a small skew into the future, and
//! a lifecycle event may not be dated before the latest time already recorded
//! for the current cycle.

use chrono::{DateTime, Duration, Utc};

/// Maximum accepted clock skew into the future, in seconds.
pub const MAX_EVENT_FUTURE_SKEW_SECONDS: i64 = 300;

/// Why an `occurred_at` value was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventTimeError {
    /// `occurred_at` is more than the allowed skew after the server receive time.
    FutureBeyondSkew,
    /// `occurred_at` is earlier than a time already recorded for the current cycle.
    BeforeLatestEvent,
}

impl EventTimeError {
    /// Human-readable message used in `400 invalid_request` responses.
    pub fn message(self) -> String {
        match self {
            EventTimeError::FutureBeyondSkew => format!(
                "occurred_at must not be more than {MAX_EVENT_FUTURE_SKEW_SECONDS} seconds in the future"
            ),
            EventTimeError::BeforeLatestEvent => {
                "occurred_at must not be earlier than the latest recorded time for the current ticket cycle".to_string()
            }
        }
    }
}

/// Validates a caller-supplied event time against the server receive time and
/// the latest time already recorded for the current cycle.
///
/// Creation passes `latest_prior = None` so an offline submission can carry an
/// arbitrarily old capture time. Lifecycle transitions pass the latest
/// recorded timestamp of the current cycle. Equality is allowed because
/// clients commonly submit second-precision timestamps.
pub fn validate_event_time(
    occurred_at: DateTime<Utc>,
    received_at: DateTime<Utc>,
    latest_prior: Option<DateTime<Utc>>,
) -> Result<(), EventTimeError> {
    if occurred_at > received_at + Duration::seconds(MAX_EVENT_FUTURE_SKEW_SECONDS) {
        return Err(EventTimeError::FutureBeyondSkew);
    }
    if let Some(prior) = latest_prior {
        if occurred_at < prior {
            return Err(EventTimeError::BeforeLatestEvent);
        }
    }
    Ok(())
}
