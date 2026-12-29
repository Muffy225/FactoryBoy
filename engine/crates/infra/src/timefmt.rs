//! Timestamp formatting shared by snapshots, ledger payloads, and projections.
//!
//! All API timestamps are RFC 3339 UTC with `Z` and minimal fractional digits
//! where present (`SecondsFormat::AutoSi`).

use chrono::{DateTime, SecondsFormat, Utc};

/// Formats a UTC instant as RFC 3339 with `Z`.
pub fn format_ts(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Parses an RFC 3339 string into a UTC instant.
pub fn parse_ts(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|parsed| parsed.with_timezone(&Utc))
}

/// Converts a BSON DateTime millisecond value to RFC 3339 UTC.
pub fn format_millis(millis: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(millis).map(format_ts)
}
