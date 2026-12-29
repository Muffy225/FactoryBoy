use chrono::{DateTime, Duration, FixedOffset, TimeZone, Utc};
use factoryboy_core::{
    sha256_hex, ActorRole, DigestInput, EventType, OperationKind, ReopenReason, TicketStatus,
};

fn sample() -> DigestInput {
    DigestInput {
        operation: OperationKind::TransitionTicket,
        tenant_id: "tnt_1".to_string(),
        factory_id: "fac_1".to_string(),
        ticket_id: Some("tkt_1".to_string()),
        asset_id: Some("ast_1".to_string()),
        event_type: EventType::Reopened,
        actor_id: "actor_1".to_string(),
        actor_role: ActorRole::OperatorReporter,
        occurred_at: Utc.with_ymd_and_hms(2026, 12, 29, 4, 30, 0).unwrap(),
        expected_status: Some(TicketStatus::Resolved),
        expected_cycle_no: Some(1),
        reason: Some(ReopenReason::FailedVerification),
        source_submission_id: Some("sub_1".to_string()),
        source_form_version: Some("v1".to_string()),
    }
}

fn is_lower_hex_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[test]
fn sha256_hex_known_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn canonical_json_has_fixed_field_order_and_normalized_time() {
    let input = sample();
    let expected = concat!(
        "{",
        "\"operation\":\"transition_ticket\",",
        "\"tenant_id\":\"tnt_1\",",
        "\"factory_id\":\"fac_1\",",
        "\"ticket_id\":\"tkt_1\",",
        "\"asset_id\":\"ast_1\",",
        "\"event_type\":\"ticket.reopened\",",
        "\"actor_id\":\"actor_1\",",
        "\"actor_role\":\"operator_reporter\",",
        "\"occurred_at\":\"2026-12-29T04:30:00Z\",",
        "\"expected_status\":\"Resolved\",",
        "\"expected_cycle_no\":1,",
        "\"reason\":\"failed_verification\",",
        "\"source_submission_id\":\"sub_1\",",
        "\"source_form_version\":\"v1\"",
        "}"
    );
    assert_eq!(input.canonical_json(), expected);

    let digest = input.digest_hex();
    assert!(is_lower_hex_sha256(&digest));
    assert_eq!(digest, sha256_hex(expected.as_bytes()));
    // event_id is the dedupe key and is not part of the payload digest input.
    assert!(!input.canonical_json().contains("\"event_id\""));
}

#[test]
fn digest_is_deterministic() {
    let input = sample();
    let first = input.digest_hex();
    for _ in 0..100 {
        assert_eq!(sample().digest_hex(), first);
        assert_eq!(input.canonical_json(), sample().canonical_json());
    }
}

#[test]
fn changing_any_field_changes_the_digest() {
    let original = sample();
    let original_digest = original.digest_hex();
    let original_json = original.canonical_json();

    let mut mutations: Vec<(&str, DigestInput)> = Vec::new();
    macro_rules! mutate {
        ($name:literal, $body:expr) => {{
            let mut changed = sample();
            let change: fn(&mut DigestInput) = $body;
            change(&mut changed);
            mutations.push(($name, changed));
        }};
    }

    mutate!("operation", |input| {
        input.operation = OperationKind::CreateTicket;
    });
    mutate!("tenant_id", |input| {
        input.tenant_id = "tnt_2".to_string();
    });
    mutate!("factory_id", |input| {
        input.factory_id = "fac_2".to_string();
    });
    mutate!("ticket_id", |input| {
        input.ticket_id = Some("tkt_2".to_string());
    });
    mutate!("ticket_id_null", |input| {
        input.ticket_id = None;
    });
    mutate!("asset_id", |input| {
        input.asset_id = None;
    });
    mutate!("event_type", |input| {
        input.event_type = EventType::Verified;
    });
    mutate!("actor_id", |input| {
        input.actor_id = "actor_2".to_string();
    });
    mutate!("actor_role", |input| {
        input.actor_role = ActorRole::OwnerManager;
    });
    mutate!("occurred_at", |input| {
        input.occurred_at += Duration::seconds(1);
    });
    mutate!("expected_status", |input| {
        input.expected_status = Some(TicketStatus::Verified);
    });
    mutate!("expected_status_null", |input| {
        input.expected_status = None;
    });
    mutate!("expected_cycle_no", |input| {
        input.expected_cycle_no = Some(2);
    });
    mutate!("reason", |input| {
        input.reason = Some(ReopenReason::Recurrence);
    });
    mutate!("source_submission_id", |input| {
        input.source_submission_id = None;
    });
    mutate!("source_form_version", |input| {
        input.source_form_version = Some("v2".to_string());
    });

    // 16 mutations covering all 14 fields (including some nullable transitions).
    assert_eq!(mutations.len(), 16);
    for (name, changed) in mutations {
        assert_ne!(changed.canonical_json(), original_json, "field {name}");
        assert_ne!(changed.digest_hex(), original_digest, "field {name}");
    }
}

#[test]
fn equivalent_instants_with_different_offsets_hash_identically() {
    let baseline = sample();
    let baseline_digest = baseline.digest_hex();

    // 2026-12-29T10:00:00+05:30 equals 2026-12-29T04:30:00Z.
    let east = FixedOffset::east_opt(5 * 3600 + 30 * 60).unwrap();
    let local_east = east.with_ymd_and_hms(2026, 12, 29, 10, 0, 0).unwrap();
    let mut from_east = sample();
    from_east.occurred_at = local_east.with_timezone(&Utc);
    assert_eq!(from_east.canonical_json(), baseline.canonical_json());
    assert_eq!(from_east.digest_hex(), baseline_digest);

    // 2026-12-28T23:30:00-05:00 also equals 2026-12-29T04:30:00Z.
    let west = FixedOffset::west_opt(5 * 3600).unwrap();
    let local_west = west.with_ymd_and_hms(2026, 12, 28, 23, 30, 0).unwrap();
    let mut from_west = sample();
    from_west.occurred_at = local_west.with_timezone(&Utc);
    assert_eq!(from_west.canonical_json(), baseline.canonical_json());
    assert_eq!(from_west.digest_hex(), baseline_digest);

    // Same result when parsed from RFC 3339 text.
    let parsed = DateTime::parse_from_rfc3339("2026-12-29T10:00:00+05:30").unwrap();
    let mut from_parsed = sample();
    from_parsed.occurred_at = parsed.with_timezone(&Utc);
    assert_eq!(from_parsed.digest_hex(), baseline_digest);
}

#[test]
fn subsecond_instants_normalize_consistently() {
    let base = Utc.with_ymd_and_hms(2026, 12, 29, 4, 30, 0).unwrap();

    let mut millis = sample();
    millis.occurred_at = base + Duration::milliseconds(123);
    assert!(millis
        .canonical_json()
        .contains("\"occurred_at\":\"2026-12-29T04:30:00.123Z\""));
    let parsed_millis =
        DateTime::parse_from_rfc3339("2026-12-29T10:00:00.123+05:30").unwrap();
    let mut millis_from_offset = sample();
    millis_from_offset.occurred_at = parsed_millis.with_timezone(&Utc);
    assert_eq!(millis_from_offset.digest_hex(), millis.digest_hex());

    let mut micros = sample();
    micros.occurred_at = base + Duration::microseconds(123_456);
    assert!(micros
        .canonical_json()
        .contains("\"occurred_at\":\"2026-12-29T04:30:00.123456Z\""));

    let mut zero_fraction = sample();
    zero_fraction.occurred_at = base;
    assert!(zero_fraction
        .canonical_json()
        .contains("\"occurred_at\":\"2026-12-29T04:30:00Z\""));
}

#[test]
fn creation_shape_serializes_absent_fields_as_null() {
    let input = DigestInput {
        operation: OperationKind::CreateTicket,
        tenant_id: "tnt_1".to_string(),
        factory_id: "fac_1".to_string(),
        ticket_id: None,
        asset_id: Some("ast_1".to_string()),
        event_type: EventType::Created,
        actor_id: "actor_1".to_string(),
        actor_role: ActorRole::OperatorReporter,
        occurred_at: Utc.with_ymd_and_hms(2026, 12, 29, 4, 30, 0).unwrap(),
        expected_status: None,
        expected_cycle_no: None,
        reason: None,
        source_submission_id: Some("sub_1".to_string()),
        source_form_version: None,
    };
    let json = input.canonical_json();
    assert!(json.starts_with("{\"operation\":\"create_ticket\","));
    assert!(json.contains("\"ticket_id\":null"));
    assert!(json.contains("\"event_type\":\"ticket.created\""));
    assert!(json.contains("\"expected_status\":null"));
    assert!(json.contains("\"expected_cycle_no\":null"));
    assert!(json.contains("\"reason\":null"));
    assert!(json.contains("\"source_form_version\":null"));
    assert!(is_lower_hex_sha256(&input.digest_hex()));
}
