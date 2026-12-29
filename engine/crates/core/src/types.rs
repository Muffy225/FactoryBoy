//! Domain enums with exact wire strings and C ABI integer mappings.
//!
//! Canonical names follow `docs/mvp-scope.md` and `docs/architecture.md`.
//! `Closed` is a derived reporting label only and is deliberately absent.

use std::fmt;

use serde::{Deserialize, Serialize};

use factoryboy_engine_ffi::{
    FB_EVENT_ACKNOWLEDGE, FB_EVENT_CREATE, FB_EVENT_REOPEN, FB_EVENT_RESOLVE, FB_EVENT_STILL_DOWN,
    FB_EVENT_VERIFY, FB_REASON_FAILED_VERIFICATION, FB_REASON_RECURRENCE, FB_REASON_STILL_DOWN,
    FB_ROLE_OPERATOR_REPORTER, FB_ROLE_OWNER_MANAGER, FB_ROLE_SUPERVISOR_TECHNICIAN,
    FB_STATUS_ACKNOWLEDGED, FB_STATUS_NEW, FB_STATUS_REOPENED, FB_STATUS_RESOLVED,
    FB_STATUS_VERIFIED,
};

/// Ticket workflow status. `Closed` is never a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TicketStatus {
    /// Cycle opened; no acknowledgement yet.
    #[serde(rename = "New")]
    New,
    /// A supervisor/technician owns the current cycle.
    #[serde(rename = "Acknowledged")]
    Acknowledged,
    /// Fix reported; awaiting verification.
    #[serde(rename = "Resolved")]
    Resolved,
    /// Normal successful end state of the current cycle.
    #[serde(rename = "Verified")]
    Verified,
    /// A new cycle has started after Still Down or Reopen.
    #[serde(rename = "Reopened")]
    Reopened,
}

impl TicketStatus {
    /// Canonical wire strings for every real status (never includes `Closed`).
    pub const ALL: [TicketStatus; 5] = [
        TicketStatus::New,
        TicketStatus::Acknowledged,
        TicketStatus::Resolved,
        TicketStatus::Verified,
        TicketStatus::Reopened,
    ];

    /// Exact PascalCase wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            TicketStatus::New => "New",
            TicketStatus::Acknowledged => "Acknowledged",
            TicketStatus::Resolved => "Resolved",
            TicketStatus::Verified => "Verified",
            TicketStatus::Reopened => "Reopened",
        }
    }

    /// Maps to the C++ status integer (never `FB_STATUS_NONE`).
    pub const fn to_i32(self) -> i32 {
        match self {
            TicketStatus::New => FB_STATUS_NEW,
            TicketStatus::Acknowledged => FB_STATUS_ACKNOWLEDGED,
            TicketStatus::Resolved => FB_STATUS_RESOLVED,
            TicketStatus::Verified => FB_STATUS_VERIFIED,
            TicketStatus::Reopened => FB_STATUS_REOPENED,
        }
    }

    /// Parses a real status integer; returns `None` for `NONE` (0) and unknowns.
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            FB_STATUS_NEW => Some(TicketStatus::New),
            FB_STATUS_ACKNOWLEDGED => Some(TicketStatus::Acknowledged),
            FB_STATUS_RESOLVED => Some(TicketStatus::Resolved),
            FB_STATUS_VERIFIED => Some(TicketStatus::Verified),
            FB_STATUS_REOPENED => Some(TicketStatus::Reopened),
            _ => None,
        }
    }
}

impl fmt::Display for TicketStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle event type with canonical `ticket.*` wire strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventType {
    /// Creates a ticket in `New`, cycle 1.
    #[serde(rename = "ticket.created")]
    Created,
    /// `New`/`Reopened` -> `Acknowledged`.
    #[serde(rename = "ticket.acknowledged")]
    Acknowledged,
    /// `Acknowledged` -> `Resolved`.
    #[serde(rename = "ticket.resolved")]
    Resolved,
    /// `Resolved` -> `Verified`.
    #[serde(rename = "ticket.verified")]
    Verified,
    /// `Resolved` -> `Reopened`, reason `still_down`, cycle +1.
    #[serde(rename = "ticket.still_down")]
    StillDown,
    /// `Resolved`/`Verified` -> `Reopened`, reason supplied, cycle +1.
    #[serde(rename = "ticket.reopened")]
    Reopened,
}

impl EventType {
    /// Canonical event wire strings.
    pub const ALL: [EventType; 6] = [
        EventType::Created,
        EventType::Acknowledged,
        EventType::Resolved,
        EventType::Verified,
        EventType::StillDown,
        EventType::Reopened,
    ];

    /// Exact wire string (for example `ticket.still_down`).
    pub const fn as_str(self) -> &'static str {
        match self {
            EventType::Created => "ticket.created",
            EventType::Acknowledged => "ticket.acknowledged",
            EventType::Resolved => "ticket.resolved",
            EventType::Verified => "ticket.verified",
            EventType::StillDown => "ticket.still_down",
            EventType::Reopened => "ticket.reopened",
        }
    }

    /// Maps to the C++ event integer.
    pub const fn to_i32(self) -> i32 {
        match self {
            EventType::Created => FB_EVENT_CREATE,
            EventType::Acknowledged => FB_EVENT_ACKNOWLEDGE,
            EventType::Resolved => FB_EVENT_RESOLVE,
            EventType::Verified => FB_EVENT_VERIFY,
            EventType::StillDown => FB_EVENT_STILL_DOWN,
            EventType::Reopened => FB_EVENT_REOPEN,
        }
    }

    /// Parses a C++ event integer.
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            FB_EVENT_CREATE => Some(EventType::Created),
            FB_EVENT_ACKNOWLEDGE => Some(EventType::Acknowledged),
            FB_EVENT_RESOLVE => Some(EventType::Resolved),
            FB_EVENT_VERIFY => Some(EventType::Verified),
            FB_EVENT_STILL_DOWN => Some(EventType::StillDown),
            FB_EVENT_REOPEN => Some(EventType::Reopened),
            _ => None,
        }
    }
}

impl fmt::Display for EventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Proposed workflow role carried as an unverified caller claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ActorRole {
    /// Operator / line reporter.
    #[serde(rename = "operator_reporter")]
    OperatorReporter,
    /// Maintenance supervisor / technician.
    #[serde(rename = "supervisor_technician")]
    SupervisorTechnician,
    /// Owner / plant manager.
    #[serde(rename = "owner_manager")]
    OwnerManager,
}

impl ActorRole {
    /// Canonical role wire strings.
    pub const ALL: [ActorRole; 3] = [
        ActorRole::OperatorReporter,
        ActorRole::SupervisorTechnician,
        ActorRole::OwnerManager,
    ];

    /// Exact wire string (snake_case).
    pub const fn as_str(self) -> &'static str {
        match self {
            ActorRole::OperatorReporter => "operator_reporter",
            ActorRole::SupervisorTechnician => "supervisor_technician",
            ActorRole::OwnerManager => "owner_manager",
        }
    }

    /// Maps to the C++ role integer.
    pub const fn to_i32(self) -> i32 {
        match self {
            ActorRole::OperatorReporter => FB_ROLE_OPERATOR_REPORTER,
            ActorRole::SupervisorTechnician => FB_ROLE_SUPERVISOR_TECHNICIAN,
            ActorRole::OwnerManager => FB_ROLE_OWNER_MANAGER,
        }
    }

    /// Parses a C++ role integer.
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            FB_ROLE_OPERATOR_REPORTER => Some(ActorRole::OperatorReporter),
            FB_ROLE_SUPERVISOR_TECHNICIAN => Some(ActorRole::SupervisorTechnician),
            FB_ROLE_OWNER_MANAGER => Some(ActorRole::OwnerManager),
            _ => None,
        }
    }
}

impl fmt::Display for ActorRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Reason attached to a reopen/still-down cycle. Absence is `None` at the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReopenReason {
    /// Reported after `Resolved` via `ticket.still_down`.
    #[serde(rename = "still_down")]
    StillDown,
    /// Owner/manager reopened after failed verification (`Resolved`).
    #[serde(rename = "failed_verification")]
    FailedVerification,
    /// Owner/manager reopened a verified cycle for recurrence (`Verified`).
    #[serde(rename = "recurrence")]
    Recurrence,
}

impl ReopenReason {
    /// Canonical reason wire strings.
    pub const ALL: [ReopenReason; 3] = [
        ReopenReason::StillDown,
        ReopenReason::FailedVerification,
        ReopenReason::Recurrence,
    ];

    /// Exact wire string (snake_case).
    pub const fn as_str(self) -> &'static str {
        match self {
            ReopenReason::StillDown => "still_down",
            ReopenReason::FailedVerification => "failed_verification",
            ReopenReason::Recurrence => "recurrence",
        }
    }

    /// Maps to the C++ reason integer (never `FB_REASON_NONE`).
    pub const fn to_i32(self) -> i32 {
        match self {
            ReopenReason::StillDown => FB_REASON_STILL_DOWN,
            ReopenReason::FailedVerification => FB_REASON_FAILED_VERIFICATION,
            ReopenReason::Recurrence => FB_REASON_RECURRENCE,
        }
    }

    /// Parses a non-`NONE` C++ reason integer.
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            FB_REASON_STILL_DOWN => Some(ReopenReason::StillDown),
            FB_REASON_FAILED_VERIFICATION => Some(ReopenReason::FailedVerification),
            FB_REASON_RECURRENCE => Some(ReopenReason::Recurrence),
            _ => None,
        }
    }
}

impl fmt::Display for ReopenReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
