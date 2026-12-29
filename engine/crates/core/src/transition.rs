//! Domain wrapper around the C++ transition engine.
//!
//! Deterministic: no clock, I/O, IDs, or persistence here. Mapping from typed
//! domain values to the raw C ABI is total; rejections come from the engine.

use std::fmt;

use serde::{Deserialize, Serialize};

use factoryboy_engine_ffi::{
    validate_transition, TransitionInput, FB_DECISION_ALLOWED, FB_DECISION_INVALID_INPUT,
    FB_DECISION_INVALID_TRANSITION, FB_DECISION_ROLE_NOT_ALLOWED, FB_DECISION_STALE_STATE,
    FB_ENGINE_ABI_VERSION, FB_EVENT_CREATE, FB_REASON_NONE, FB_STATUS_NONE,
};

use crate::types::{ActorRole, EventType, ReopenReason, TicketStatus};

/// Structured reason a transition was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectionKind {
    /// Malformed input: bad ABI, enum, cycle pairing, or reason shape.
    InvalidInput,
    /// `current_*` does not match the caller's `expected_*` (stale state).
    StaleState,
    /// Event is not structurally legal from the current status.
    InvalidTransition,
    /// Actor role is not authorized for this structurally legal transition.
    RoleNotAllowed,
}

impl RejectionKind {
    /// Stable snake_case code, also used for serialization.
    pub const fn as_str(self) -> &'static str {
        match self {
            RejectionKind::InvalidInput => "invalid_input",
            RejectionKind::StaleState => "stale_state",
            RejectionKind::InvalidTransition => "invalid_transition",
            RejectionKind::RoleNotAllowed => "role_not_allowed",
        }
    }
}

impl fmt::Display for RejectionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Rejection payload returned instead of an allowed transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rejection {
    /// Why the transition was rejected.
    pub kind: RejectionKind,
}

impl Rejection {
    /// Constructs a rejection of the given kind.
    pub const fn new(kind: RejectionKind) -> Self {
        Self { kind }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind.as_str())
    }
}

/// Result of evaluating a transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransitionEvaluation {
    /// Transition permitted; state may be mutated as described.
    Allowed {
        /// Status the ticket moves to.
        next_status: TicketStatus,
        /// Cycle number after the transition.
        next_cycle_no: u32,
        /// Cycle increment (0 or 1).
        cycle_increment: u32,
        /// Normalized reason, if the transition opened a cycle.
        normalized_reason: Option<ReopenReason>,
    },
    /// Transition rejected; state must not change.
    Rejected(Rejection),
}

impl TransitionEvaluation {
    /// Returns true only for [`TransitionEvaluation::Allowed`].
    pub const fn is_allowed(&self) -> bool {
        matches!(self, TransitionEvaluation::Allowed { .. })
    }

    /// Returns the rejection if rejected.
    pub const fn rejection(&self) -> Option<Rejection> {
        match self {
            TransitionEvaluation::Rejected(rejection) => Some(*rejection),
            TransitionEvaluation::Allowed { .. } => None,
        }
    }
}

/// Typed input for a lifecycle transition on an existing ticket.
///
/// `current_status`/`current_cycle_no` are the persisted ticket state;
/// `expected_status`/`expected_cycle_no` are what the caller expected. A
/// mismatch yields [`RejectionKind::StaleState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EngineRequest {
    /// Persisted current status.
    pub current_status: TicketStatus,
    /// Persisted current cycle number.
    pub current_cycle_no: u32,
    /// Status the caller expects (optimistic check).
    pub expected_status: TicketStatus,
    /// Cycle number the caller expects (optimistic check).
    pub expected_cycle_no: u32,
    /// Lifecycle event to apply.
    pub event_type: EventType,
    /// Acting role (unverified caller claim).
    pub actor_role: ActorRole,
    /// Reopen reason for `ticket.reopened`; `None` otherwise.
    pub reopen_reason: Option<ReopenReason>,
}

impl EngineRequest {
    /// Constructs a request from typed fields.
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        current_status: TicketStatus,
        current_cycle_no: u32,
        expected_status: TicketStatus,
        expected_cycle_no: u32,
        event_type: EventType,
        actor_role: ActorRole,
        reopen_reason: Option<ReopenReason>,
    ) -> Self {
        Self {
            current_status,
            current_cycle_no,
            expected_status,
            expected_cycle_no,
            event_type,
            actor_role,
            reopen_reason,
        }
    }

    /// Converts to the raw C ABI input.
    ///
    /// Cycle values above `i32::MAX` cast to negative values and are therefore
    /// rejected by the engine as `INVALID_INPUT` rather than saturating.
    pub fn to_transition_input(&self) -> TransitionInput {
        TransitionInput {
            abi_version: FB_ENGINE_ABI_VERSION,
            current_status: self.current_status.to_i32(),
            current_cycle_no: self.current_cycle_no as i32,
            expected_status: self.expected_status.to_i32(),
            expected_cycle_no: self.expected_cycle_no as i32,
            event_type: self.event_type.to_i32(),
            actor_role: self.actor_role.to_i32(),
            reopen_reason: self
                .reopen_reason
                .map_or(FB_REASON_NONE, |reason| reason.to_i32()),
        }
    }
}

/// Builds the raw engine input for creating a ticket: current and expected
/// status `NONE` with cycle 0, event `ticket.created`, reason `NONE`.
pub fn creation_input(actor_role: ActorRole) -> TransitionInput {
    TransitionInput {
        abi_version: FB_ENGINE_ABI_VERSION,
        current_status: FB_STATUS_NONE,
        current_cycle_no: 0,
        expected_status: FB_STATUS_NONE,
        expected_cycle_no: 0,
        event_type: FB_EVENT_CREATE,
        actor_role: actor_role.to_i32(),
        reopen_reason: FB_REASON_NONE,
    }
}

/// Evaluates the creation event through the same engine. On success the
/// result is `New`, cycle 1, increment 1.
pub fn evaluate_creation(actor_role: ActorRole) -> TransitionEvaluation {
    evaluate_raw(&creation_input(actor_role))
}

/// Evaluates a typed lifecycle transition through the C++ engine.
pub fn evaluate_transition(request: &EngineRequest) -> TransitionEvaluation {
    evaluate_raw(&request.to_transition_input())
}

/// Evaluates a raw C ABI input and maps the output into domain types.
///
/// If the C++ module ever reported `ALLOWED` with fields that cannot be mapped
/// (which the ABI contract forbids), this returns `Rejected(InvalidInput)`.
pub fn evaluate_raw(input: &TransitionInput) -> TransitionEvaluation {
    let output = validate_transition(input);
    match output.decision {
        FB_DECISION_ALLOWED => {
            let next_status = TicketStatus::from_i32(output.next_status);
            let next_cycle_no = u32::try_from(output.next_cycle_no).ok();
            let cycle_increment = u32::try_from(output.cycle_increment).ok();
            let normalized_reason = match output.normalized_reason {
                FB_REASON_NONE => Some(None),
                other => ReopenReason::from_i32(other).map(Some),
            };
            match (next_status, next_cycle_no, cycle_increment, normalized_reason) {
                (Some(next_status), Some(next_cycle_no), Some(cycle_increment), Some(reason)) => {
                    TransitionEvaluation::Allowed {
                        next_status,
                        next_cycle_no,
                        cycle_increment,
                        normalized_reason: reason,
                    }
                }
                _ => TransitionEvaluation::Rejected(Rejection::new(RejectionKind::InvalidInput)),
            }
        }
        decision => {
            let kind = match decision {
                FB_DECISION_INVALID_INPUT => RejectionKind::InvalidInput,
                FB_DECISION_STALE_STATE => RejectionKind::StaleState,
                FB_DECISION_INVALID_TRANSITION => RejectionKind::InvalidTransition,
                FB_DECISION_ROLE_NOT_ALLOWED => RejectionKind::RoleNotAllowed,
                _ => RejectionKind::InvalidInput,
            };
            TransitionEvaluation::Rejected(Rejection::new(kind))
        }
    }
}
