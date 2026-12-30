use chrono::{DateTime, Duration, Utc};
use factoryboy_core::{
    validate_event_time, EventTimeError, MAX_EVENT_FUTURE_SKEW_SECONDS,
};

fn at(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("valid RFC 3339 fixture")
        .with_timezone(&Utc)
}

#[test]
fn creation_allows_arbitrarily_old_offline_capture_time() {
    let received = at("2026-12-30T10:00:00Z");
    let occurred = at("2026-12-01T08:00:00Z");
    assert_eq!(validate_event_time(occurred, received, None), Ok(()));
}

#[test]
fn rejects_occurred_at_before_latest_prior() {
    let received = at("2026-12-30T10:00:00Z");
    let prior = at("2026-12-30T09:30:00Z");
    let occurred = prior - Duration::seconds(1);
    assert_eq!(
        validate_event_time(occurred, received, Some(prior)),
        Err(EventTimeError::BeforeLatestEvent)
    );
}

#[test]
fn allows_occurred_at_equal_to_latest_prior() {
    let received = at("2026-12-30T10:00:00Z");
    let prior = at("2026-12-30T09:30:00Z");
    assert_eq!(validate_event_time(prior, received, Some(prior)), Ok(()));
}

#[test]
fn allows_occurred_at_at_future_skew_boundary() {
    let received = at("2026-12-30T10:00:00Z");
    let occurred = received + Duration::seconds(MAX_EVENT_FUTURE_SKEW_SECONDS);
    assert_eq!(validate_event_time(occurred, received, None), Ok(()));
}

#[test]
fn rejects_occurred_at_beyond_future_skew() {
    let received = at("2026-12-30T10:00:00Z");
    let occurred = received + Duration::seconds(MAX_EVENT_FUTURE_SKEW_SECONDS + 1);
    assert_eq!(
        validate_event_time(occurred, received, None),
        Err(EventTimeError::FutureBeyondSkew)
    );
}

#[test]
fn future_skew_is_checked_before_prior_order() {
    let received = at("2026-12-30T10:00:00Z");
    let prior = at("2026-12-30T09:30:00Z");
    let occurred = received + Duration::seconds(MAX_EVENT_FUTURE_SKEW_SECONDS + 60);
    assert_eq!(
        validate_event_time(occurred, received, Some(prior)),
        Err(EventTimeError::FutureBeyondSkew)
    );
}

#[test]
fn error_messages_are_stable_and_do_not_leak_inputs() {
    assert!(EventTimeError::FutureBeyondSkew
        .message()
        .contains("300 seconds"));
    assert!(EventTimeError::BeforeLatestEvent
        .message()
        .contains("latest recorded time"));
}
