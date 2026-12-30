#![forbid(unsafe_code)]
//! FactoryBoy engine core: deterministic domain types, transition evaluation
//! through the C++ transition module, and canonical payload digest helpers.
//!
//! This crate has no HTTP, database, cache, or orchestration logic. The
//! engine service layer (workstream 2) owns those concerns. All wire strings
//! follow `docs/mvp-scope.md` and `docs/architecture.md`.

mod digest;
mod event_time;
mod transition;
mod types;

pub use digest::{normalize_occurred_at, sha256_hex, DigestInput, OperationKind};
pub use event_time::{
    validate_event_time, EventTimeError, MAX_EVENT_FUTURE_SKEW_SECONDS,
};
pub use transition::{
    creation_input, evaluate_creation, evaluate_raw, evaluate_transition, EngineRequest,
    Rejection, RejectionKind, TransitionEvaluation,
};
pub use types::{ActorRole, EventType, ReopenReason, TicketStatus};
