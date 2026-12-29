use factoryboy_core::{ActorRole, EventType, Rejection, RejectionKind, ReopenReason, TicketStatus};

#[test]
fn ticket_status_wire_strings_are_exact_pascal_case() {
    let expected = [
        (TicketStatus::New, "New"),
        (TicketStatus::Acknowledged, "Acknowledged"),
        (TicketStatus::Resolved, "Resolved"),
        (TicketStatus::Verified, "Verified"),
        (TicketStatus::Reopened, "Reopened"),
    ];
    assert_eq!(TicketStatus::ALL.len(), expected.len());
    for (status, wire) in expected {
        let json = serde_json::to_string(&status).unwrap();
        assert_eq!(json, format!("\"{wire}\""));
        assert_eq!(status.as_str(), wire);
        assert_eq!(status.to_string(), wire);
        let parsed: TicketStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, status);
    }
}

#[test]
fn closed_is_never_a_status() {
    for status in TicketStatus::ALL {
        let json = serde_json::to_string(&status).unwrap();
        assert!(!json.contains("Closed"));
        assert_ne!(json, "\"Closed\"");
    }
    assert!(serde_json::from_str::<TicketStatus>("\"Closed\"").is_err());
    // 6 would be the next integer after Reopened; there is no Closed status.
    assert_eq!(TicketStatus::from_i32(0), None);
    assert_eq!(TicketStatus::from_i32(6), None);
    assert_eq!(TicketStatus::from_i32(-1), None);
    for status in TicketStatus::ALL {
        assert_eq!(TicketStatus::from_i32(status.to_i32()), Some(status));
    }
}

#[test]
fn event_type_wire_strings_and_ffi_mapping() {
    let expected = [
        (EventType::Created, "ticket.created", 1),
        (EventType::Acknowledged, "ticket.acknowledged", 2),
        (EventType::Resolved, "ticket.resolved", 3),
        (EventType::Verified, "ticket.verified", 4),
        (EventType::StillDown, "ticket.still_down", 5),
        (EventType::Reopened, "ticket.reopened", 6),
    ];
    assert_eq!(EventType::ALL.len(), expected.len());
    for (event, wire, raw) in expected {
        assert_eq!(serde_json::to_string(&event).unwrap(), format!("\"{wire}\""));
        assert_eq!(event.as_str(), wire);
        assert_eq!(event.to_i32(), raw);
        assert_eq!(EventType::from_i32(raw), Some(event));
        let parsed: EventType = serde_json::from_str(&format!("\"{wire}\"")).unwrap();
        assert_eq!(parsed, event);
    }
    assert_eq!(EventType::from_i32(0), None);
    assert_eq!(EventType::from_i32(7), None);
    assert!(serde_json::from_str::<EventType>("\"ticket.closed\"").is_err());
}

#[test]
fn actor_role_wire_strings_and_ffi_mapping() {
    let expected = [
        (ActorRole::OperatorReporter, "operator_reporter", 1),
        (ActorRole::SupervisorTechnician, "supervisor_technician", 2),
        (ActorRole::OwnerManager, "owner_manager", 3),
    ];
    assert_eq!(ActorRole::ALL.len(), expected.len());
    for (role, wire, raw) in expected {
        assert_eq!(serde_json::to_string(&role).unwrap(), format!("\"{wire}\""));
        assert_eq!(role.as_str(), wire);
        assert_eq!(role.to_i32(), raw);
        assert_eq!(ActorRole::from_i32(raw), Some(role));
        let parsed: ActorRole = serde_json::from_str(&format!("\"{wire}\"")).unwrap();
        assert_eq!(parsed, role);
    }
    assert_eq!(ActorRole::from_i32(0), None);
    assert_eq!(ActorRole::from_i32(4), None);
    assert!(serde_json::from_str::<ActorRole>("\"admin\"").is_err());
}

#[test]
fn reopen_reason_wire_strings_and_ffi_mapping() {
    let expected = [
        (ReopenReason::StillDown, "still_down", 1),
        (ReopenReason::FailedVerification, "failed_verification", 2),
        (ReopenReason::Recurrence, "recurrence", 3),
    ];
    assert_eq!(ReopenReason::ALL.len(), expected.len());
    for (reason, wire, raw) in expected {
        assert_eq!(
            serde_json::to_string(&reason).unwrap(),
            format!("\"{wire}\"")
        );
        assert_eq!(reason.as_str(), wire);
        assert_eq!(reason.to_i32(), raw);
        assert_eq!(ReopenReason::from_i32(raw), Some(reason));
        let parsed: ReopenReason = serde_json::from_str(&format!("\"{wire}\"")).unwrap();
        assert_eq!(parsed, reason);
    }
    // 0 is the internal NONE sentinel and is not a domain reason.
    assert_eq!(ReopenReason::from_i32(0), None);
    assert_eq!(ReopenReason::from_i32(4), None);
    assert!(serde_json::from_str::<ReopenReason>("\"none\"").is_err());
}

#[test]
fn rejection_kind_codes_and_serialization() {
    let expected = [
        (RejectionKind::InvalidInput, "invalid_input"),
        (RejectionKind::StaleState, "stale_state"),
        (RejectionKind::InvalidTransition, "invalid_transition"),
        (RejectionKind::RoleNotAllowed, "role_not_allowed"),
    ];
    for (kind, wire) in expected {
        assert_eq!(kind.as_str(), wire);
        assert_eq!(serde_json::to_string(&kind).unwrap(), format!("\"{wire}\""));
        let rejection = Rejection::new(kind);
        assert_eq!(rejection.kind, kind);
        let json = serde_json::to_string(&rejection).unwrap();
        assert_eq!(json, format!("{{\"kind\":\"{wire}\"}}"));
        let parsed: Rejection = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, rejection);
    }
}
