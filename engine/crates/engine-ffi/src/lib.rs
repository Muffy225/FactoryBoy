#![deny(unsafe_op_in_unsafe_fn)]
//! Safe Rust bindings to the FactoryBoy C++ transition engine (C ABI version 1).
//!
//! This is the only FactoryBoy crate that contains `unsafe` code. It declares
//! the C ABI layout with fixed-width integer fields and exposes safe wrappers.
//! The C++ header is `engine/native/engine/factoryboy_engine.h`.

/// ABI version understood by both this crate and the linked C++ module.
pub const FB_ENGINE_ABI_VERSION: u32 = 1;

/// Ticket status: no ticket yet (used only as creation input).
pub const FB_STATUS_NONE: i32 = 0;
/// Ticket status `New`.
pub const FB_STATUS_NEW: i32 = 1;
/// Ticket status `Acknowledged`.
pub const FB_STATUS_ACKNOWLEDGED: i32 = 2;
/// Ticket status `Resolved`.
pub const FB_STATUS_RESOLVED: i32 = 3;
/// Ticket status `Verified`.
pub const FB_STATUS_VERIFIED: i32 = 4;
/// Ticket status `Reopened`.
pub const FB_STATUS_REOPENED: i32 = 5;

/// Event `ticket.created`.
pub const FB_EVENT_CREATE: i32 = 1;
/// Event `ticket.acknowledged`.
pub const FB_EVENT_ACKNOWLEDGE: i32 = 2;
/// Event `ticket.resolved`.
pub const FB_EVENT_RESOLVE: i32 = 3;
/// Event `ticket.verified`.
pub const FB_EVENT_VERIFY: i32 = 4;
/// Event `ticket.still_down`.
pub const FB_EVENT_STILL_DOWN: i32 = 5;
/// Event `ticket.reopened`.
pub const FB_EVENT_REOPEN: i32 = 6;

/// Role `operator_reporter`.
pub const FB_ROLE_OPERATOR_REPORTER: i32 = 1;
/// Role `supervisor_technician`.
pub const FB_ROLE_SUPERVISOR_TECHNICIAN: i32 = 2;
/// Role `owner_manager`.
pub const FB_ROLE_OWNER_MANAGER: i32 = 3;

/// No reopen reason supplied.
pub const FB_REASON_NONE: i32 = 0;
/// Reason `still_down`.
pub const FB_REASON_STILL_DOWN: i32 = 1;
/// Reason `failed_verification`.
pub const FB_REASON_FAILED_VERIFICATION: i32 = 2;
/// Reason `recurrence`.
pub const FB_REASON_RECURRENCE: i32 = 3;

/// Decision: transition allowed.
pub const FB_DECISION_ALLOWED: i32 = 0;
/// Decision: malformed input (bad ABI, enum, cycle, reason shape, or null pointer).
pub const FB_DECISION_INVALID_INPUT: i32 = 1;
/// Decision: `current_*` does not match the caller's `expected_*`.
pub const FB_DECISION_STALE_STATE: i32 = 2;
/// Decision: event is not structurally legal from the current status.
pub const FB_DECISION_INVALID_TRANSITION: i32 = 3;
/// Decision: actor role is not authorized for this structurally legal transition.
pub const FB_DECISION_ROLE_NOT_ALLOWED: i32 = 4;

/// Input layout for `fb_validate_transition`. Matches `fb_transition_input`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TransitionInput {
    /// Must equal [`FB_ENGINE_ABI_VERSION`].
    pub abi_version: u32,
    /// Current ticket status (`FB_STATUS_*`).
    pub current_status: i32,
    /// Current ticket cycle number (0 only when status is `NONE`).
    pub current_cycle_no: i32,
    /// Status the caller believes the ticket is in.
    pub expected_status: i32,
    /// Cycle number the caller believes the ticket is in.
    pub expected_cycle_no: i32,
    /// Lifecycle event (`FB_EVENT_*`).
    pub event_type: i32,
    /// Acting role (`FB_ROLE_*`).
    pub actor_role: i32,
    /// Reopen reason (`FB_REASON_*`).
    pub reopen_reason: i32,
}

/// Output layout for `fb_validate_transition`. Matches `fb_transition_output`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TransitionOutput {
    /// Decision (`FB_DECISION_*`).
    pub decision: i32,
    /// Next ticket status when allowed, otherwise 0.
    pub next_status: i32,
    /// Next cycle number when allowed, otherwise 0.
    pub next_cycle_no: i32,
    /// Cycle increment when allowed, otherwise 0.
    pub cycle_increment: i32,
    /// Normalized reason when allowed, otherwise 0.
    pub normalized_reason: i32,
}

unsafe extern "C" {
    fn fb_engine_abi_version() -> u32;
    fn fb_validate_transition(
        input: *const TransitionInput,
        output: *mut TransitionOutput,
    ) -> i32;
}

/// Returns the linked C++ module's ABI version.
pub fn engine_abi_version() -> u32 {
    // SAFETY: no arguments, no preconditions, pure function.
    unsafe { fb_engine_abi_version() }
}

/// Validates a transition through the C++ module.
///
/// The output is always zero-initialized before the call. On
/// [`FB_DECISION_ALLOWED`] every field is populated; on any rejection only
/// `decision` is non-zero.
pub fn validate_transition(input: &TransitionInput) -> TransitionOutput {
    let mut output = TransitionOutput::default();
    // SAFETY: both pointers are valid, aligned, non-null and point to live
    // `#[repr(C)]` values matching the C ABI layout for the duration of the call.
    let _ = unsafe {
        fb_validate_transition(
            input as *const TransitionInput,
            &mut output as *mut TransitionOutput,
        )
    };
    output
}

/// Raw C ABI entry point, exposed so callers and tests can exercise null
/// pointers and raw decision codes.
///
/// Returns the decision code. If `output` is non-null it is always zeroed
/// first and `(*output).decision` is set; if `input` or `output` is null the
/// return value is [`FB_DECISION_INVALID_INPUT`].
///
/// # Safety
///
/// `input` must be null or point to a readable, aligned [`TransitionInput`].
/// `output` must be null or point to a writable, aligned [`TransitionOutput`].
/// Neither pointer may alias an object that is concurrently accessed.
pub unsafe fn validate_transition_raw(
    input: *const TransitionInput,
    output: *mut TransitionOutput,
) -> i32 {
    // SAFETY: caller upholds the pointer contract documented above.
    unsafe { fb_validate_transition(input, output) }
}
