use factoryboy_core::{
    creation_input, evaluate_creation, evaluate_raw, evaluate_transition, ActorRole, EngineRequest,
    EventType, Rejection, RejectionKind, ReopenReason, TicketStatus, TransitionEvaluation,
};
use factoryboy_engine_ffi::{TransitionInput, FB_ENGINE_ABI_VERSION};

fn request(
    current_status: TicketStatus,
    current_cycle_no: u32,
    expected_status: TicketStatus,
    expected_cycle_no: u32,
    event_type: EventType,
    actor_role: ActorRole,
    reopen_reason: Option<ReopenReason>,
) -> EngineRequest {
    EngineRequest::new(
        current_status,
        current_cycle_no,
        expected_status,
        expected_cycle_no,
        event_type,
        actor_role,
        reopen_reason,
    )
}

fn allowed(
    next_status: TicketStatus,
    next_cycle_no: u32,
    cycle_increment: u32,
    normalized_reason: Option<ReopenReason>,
) -> TransitionEvaluation {
    TransitionEvaluation::Allowed {
        next_status,
        next_cycle_no,
        cycle_increment,
        normalized_reason,
    }
}

fn rejected(kind: RejectionKind) -> TransitionEvaluation {
    TransitionEvaluation::Rejected(Rejection::new(kind))
}

#[test]
fn happy_path_through_domain_wrapper() {
    let created = evaluate_creation(ActorRole::OperatorReporter);
    assert_eq!(
        created,
        allowed(TicketStatus::New, 1, 1, None),
        "creation must start New at cycle 1"
    );
    assert!(created.is_allowed());
    assert_eq!(created.rejection(), None);

    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::New,
            1,
            TicketStatus::New,
            1,
            EventType::Acknowledged,
            ActorRole::SupervisorTechnician,
            None,
        )),
        allowed(TicketStatus::Acknowledged, 1, 0, None)
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Acknowledged,
            1,
            TicketStatus::Acknowledged,
            1,
            EventType::Resolved,
            ActorRole::SupervisorTechnician,
            None,
        )),
        allowed(TicketStatus::Resolved, 1, 0, None)
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::Verified,
            ActorRole::OperatorReporter,
            None,
        )),
        allowed(TicketStatus::Verified, 1, 0, None)
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::Verified,
            ActorRole::OwnerManager,
            None,
        )),
        allowed(TicketStatus::Verified, 1, 0, None)
    );
}

#[test]
fn creation_only_allowed_for_operator_reporter() {
    assert_eq!(
        evaluate_creation(ActorRole::SupervisorTechnician),
        rejected(RejectionKind::RoleNotAllowed)
    );
    assert_eq!(
        evaluate_creation(ActorRole::OwnerManager),
        rejected(RejectionKind::RoleNotAllowed)
    );

    let raw = creation_input(ActorRole::OperatorReporter);
    assert_eq!(raw.abi_version, FB_ENGINE_ABI_VERSION);
    assert_eq!(raw.current_status, 0);
    assert_eq!(raw.current_cycle_no, 0);
    assert_eq!(raw.expected_status, 0);
    assert_eq!(raw.expected_cycle_no, 0);
    assert_eq!(raw.event_type, 1);
    assert_eq!(raw.actor_role, 1);
    assert_eq!(raw.reopen_reason, 0);
    assert_eq!(
        evaluate_raw(&raw),
        allowed(TicketStatus::New, 1, 1, None)
    );
}

#[test]
fn still_down_increments_cycle_and_requires_fresh_acknowledgement() {
    let still_down = evaluate_transition(&request(
        TicketStatus::Resolved,
        1,
        TicketStatus::Resolved,
        1,
        EventType::StillDown,
        ActorRole::OperatorReporter,
        None,
    ));
    assert_eq!(
        still_down,
        allowed(
            TicketStatus::Reopened,
            2,
            1,
            Some(ReopenReason::StillDown)
        )
    );

    // Fresh acknowledgement keeps cycle 2.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Reopened,
            2,
            TicketStatus::Reopened,
            2,
            EventType::Acknowledged,
            ActorRole::SupervisorTechnician,
            None,
        )),
        allowed(TicketStatus::Acknowledged, 2, 0, None)
    );

    // No skipping states from Reopened.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Reopened,
            2,
            TicketStatus::Reopened,
            2,
            EventType::Verified,
            ActorRole::OperatorReporter,
            None,
        )),
        rejected(RejectionKind::InvalidTransition)
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Reopened,
            2,
            TicketStatus::Reopened,
            2,
            EventType::Resolved,
            ActorRole::SupervisorTechnician,
            None,
        )),
        rejected(RejectionKind::InvalidTransition)
    );

    // Stale expectation (old cycle) is rejected as stale state.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Reopened,
            2,
            TicketStatus::Reopened,
            1,
            EventType::Acknowledged,
            ActorRole::SupervisorTechnician,
            None,
        )),
        rejected(RejectionKind::StaleState)
    );

    // Still Down is operator-only by default.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::StillDown,
            ActorRole::OwnerManager,
            None,
        )),
        rejected(RejectionKind::RoleNotAllowed)
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::StillDown,
            ActorRole::SupervisorTechnician,
            None,
        )),
        rejected(RejectionKind::RoleNotAllowed)
    );
}

#[test]
fn failed_verification_and_recurrence_reopens() {
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::Reopened,
            ActorRole::OwnerManager,
            Some(ReopenReason::FailedVerification),
        )),
        allowed(
            TicketStatus::Reopened,
            2,
            1,
            Some(ReopenReason::FailedVerification)
        )
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Verified,
            1,
            TicketStatus::Verified,
            1,
            EventType::Reopened,
            ActorRole::OwnerManager,
            Some(ReopenReason::Recurrence),
        )),
        allowed(
            TicketStatus::Reopened,
            2,
            1,
            Some(ReopenReason::Recurrence)
        )
    );

    // Crossed pairs are structurally invalid.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::Reopened,
            ActorRole::OwnerManager,
            Some(ReopenReason::Recurrence),
        )),
        rejected(RejectionKind::InvalidTransition)
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Verified,
            1,
            TicketStatus::Verified,
            1,
            EventType::Reopened,
            ActorRole::OwnerManager,
            Some(ReopenReason::FailedVerification),
        )),
        rejected(RejectionKind::InvalidTransition)
    );

    // Missing or still_down reason on ticket.reopened is malformed input.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::Reopened,
            ActorRole::OwnerManager,
            None,
        )),
        rejected(RejectionKind::InvalidInput)
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::Reopened,
            ActorRole::OwnerManager,
            Some(ReopenReason::StillDown),
        )),
        rejected(RejectionKind::InvalidInput)
    );

    // Structure is valid, so the wrong role reports RoleNotAllowed.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::Reopened,
            ActorRole::OperatorReporter,
            Some(ReopenReason::FailedVerification),
        )),
        rejected(RejectionKind::RoleNotAllowed)
    );
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::Verified,
            1,
            TicketStatus::Verified,
            1,
            EventType::Reopened,
            ActorRole::SupervisorTechnician,
            Some(ReopenReason::Recurrence),
        )),
        rejected(RejectionKind::RoleNotAllowed)
    );
}

#[test]
fn disallowed_transitions_and_roles() {
    let disallowed = [
        request(
            TicketStatus::New,
            1,
            TicketStatus::New,
            1,
            EventType::Resolved,
            ActorRole::SupervisorTechnician,
            None,
        ),
        request(
            TicketStatus::Acknowledged,
            1,
            TicketStatus::Acknowledged,
            1,
            EventType::Verified,
            ActorRole::OperatorReporter,
            None,
        ),
        request(
            TicketStatus::Reopened,
            2,
            TicketStatus::Reopened,
            2,
            EventType::Verified,
            ActorRole::OwnerManager,
            None,
        ),
        request(
            TicketStatus::Reopened,
            2,
            TicketStatus::Reopened,
            2,
            EventType::Resolved,
            ActorRole::SupervisorTechnician,
            None,
        ),
        request(
            TicketStatus::New,
            1,
            TicketStatus::New,
            1,
            EventType::Created,
            ActorRole::OperatorReporter,
            None,
        ),
    ];
    for case in disallowed {
        let outcome = evaluate_transition(&case);
        assert_eq!(outcome, rejected(RejectionKind::InvalidTransition), "{case:?}");
        assert!(!outcome.is_allowed());
        assert_eq!(
            outcome.rejection(),
            Some(Rejection::new(RejectionKind::InvalidTransition))
        );
    }

    let wrong_roles = [
        request(
            TicketStatus::New,
            1,
            TicketStatus::New,
            1,
            EventType::Acknowledged,
            ActorRole::OperatorReporter,
            None,
        ),
        request(
            TicketStatus::New,
            1,
            TicketStatus::New,
            1,
            EventType::Acknowledged,
            ActorRole::OwnerManager,
            None,
        ),
        request(
            TicketStatus::Acknowledged,
            1,
            TicketStatus::Acknowledged,
            1,
            EventType::Resolved,
            ActorRole::OwnerManager,
            None,
        ),
        request(
            TicketStatus::Resolved,
            1,
            TicketStatus::Resolved,
            1,
            EventType::Verified,
            ActorRole::SupervisorTechnician,
            None,
        ),
    ];
    for case in wrong_roles {
        assert_eq!(
            evaluate_transition(&case),
            rejected(RejectionKind::RoleNotAllowed),
            "{case:?}"
        );
    }
}

#[test]
fn stale_state_and_invalid_input_mapping() {
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::New,
            1,
            TicketStatus::Acknowledged,
            1,
            EventType::Acknowledged,
            ActorRole::SupervisorTechnician,
            None,
        )),
        rejected(RejectionKind::StaleState)
    );

    // Cycle 0 is not valid for a real status.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::New,
            0,
            TicketStatus::New,
            0,
            EventType::Acknowledged,
            ActorRole::SupervisorTechnician,
            None,
        )),
        rejected(RejectionKind::InvalidInput)
    );

    // A reason on a non-reopen event is malformed input.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::New,
            1,
            TicketStatus::New,
            1,
            EventType::Acknowledged,
            ActorRole::SupervisorTechnician,
            Some(ReopenReason::StillDown),
        )),
        rejected(RejectionKind::InvalidInput)
    );

    // Values above i32::MAX become negative on conversion and are invalid input.
    assert_eq!(
        evaluate_transition(&request(
            TicketStatus::New,
            u32::MAX,
            TicketStatus::New,
            u32::MAX,
            EventType::Acknowledged,
            ActorRole::SupervisorTechnician,
            None,
        )),
        rejected(RejectionKind::InvalidInput)
    );

    // Wrong ABI via raw input maps to InvalidInput.
    let bad_abi = TransitionInput {
        abi_version: 0,
        ..creation_input(ActorRole::OperatorReporter)
    };
    assert_eq!(
        evaluate_raw(&bad_abi),
        rejected(RejectionKind::InvalidInput)
    );

    // Unknown decision codes fall back to InvalidInput (defensive).
    let unknown_event = TransitionInput {
        event_type: 99,
        ..creation_input(ActorRole::OperatorReporter)
    };
    assert_eq!(
        evaluate_raw(&unknown_event),
        rejected(RejectionKind::InvalidInput)
    );
}
