//! Canonical payload digest for lifecycle events.
//!
//! The digest covers the request scope and normalized fields but excludes
//! `event_id` (the deduplication key). The canonical JSON object is built from
//! a fixed-field-order struct; `occurred_at` is normalized to UTC RFC 3339
//! with `Z` so equivalent instants with different offsets hash identically.

use std::fmt::Write as _;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::types::{ActorRole, EventType, ReopenReason, TicketStatus};

/// Which lifecycle operation the digest belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    /// `POST .../tickets` creation.
    CreateTicket,
    /// `POST .../tickets/{ticket_id}/transitions` lifecycle transition.
    TransitionTicket,
}

impl OperationKind {
    /// Exact wire string (`create_ticket` or `transition_ticket`).
    pub const fn as_str(self) -> &'static str {
        match self {
            OperationKind::CreateTicket => "create_ticket",
            OperationKind::TransitionTicket => "transition_ticket",
        }
    }
}

/// Inputs to the canonical payload digest.
///
/// Field order below is the canonical serialization order. `event_id` is
/// intentionally absent: it is the dedupe key, not part of the payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestInput {
    /// Operation kind (`create_ticket` or `transition_ticket`).
    pub operation: OperationKind,
    /// Tenant scope.
    pub tenant_id: String,
    /// Factory scope.
    pub factory_id: String,
    /// Ticket ID for lifecycle events; `None` for creation.
    pub ticket_id: Option<String>,
    /// Asset ID for creation; optional for transitions.
    pub asset_id: Option<String>,
    /// Canonical event type.
    pub event_type: EventType,
    /// Acting actor ID (caller claim).
    pub actor_id: String,
    /// Acting actor role (caller claim).
    pub actor_role: ActorRole,
    /// Event time; normalized to UTC RFC 3339 when serialized.
    pub occurred_at: DateTime<Utc>,
    /// Expected current status for lifecycle events; `None` for creation.
    pub expected_status: Option<TicketStatus>,
    /// Expected current cycle for lifecycle events; `None` for creation.
    pub expected_cycle_no: Option<u32>,
    /// Reopen/still-down reason when applicable.
    pub reason: Option<ReopenReason>,
    /// ODK/source submission reference, if any.
    pub source_submission_id: Option<String>,
    /// Source form version reference, if any.
    pub source_form_version: Option<String>,
}

#[derive(Serialize)]
struct CanonicalDigestInput<'a> {
    operation: OperationKind,
    tenant_id: &'a str,
    factory_id: &'a str,
    ticket_id: Option<&'a str>,
    asset_id: Option<&'a str>,
    event_type: EventType,
    actor_id: &'a str,
    actor_role: ActorRole,
    occurred_at: &'a str,
    expected_status: Option<TicketStatus>,
    expected_cycle_no: Option<u32>,
    reason: Option<ReopenReason>,
    source_submission_id: Option<&'a str>,
    source_form_version: Option<&'a str>,
}

/// Normalizes an instant to UTC RFC 3339 with `Z` and automatic subseconds.
pub fn normalize_occurred_at(occurred_at: &DateTime<Utc>) -> String {
    occurred_at.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

impl DigestInput {
    /// Canonical JSON string in fixed field order with normalized `occurred_at`.
    pub fn canonical_json(&self) -> String {
        let occurred_at = normalize_occurred_at(&self.occurred_at);
        let canonical = CanonicalDigestInput {
            operation: self.operation,
            tenant_id: &self.tenant_id,
            factory_id: &self.factory_id,
            ticket_id: self.ticket_id.as_deref(),
            asset_id: self.asset_id.as_deref(),
            event_type: self.event_type,
            actor_id: &self.actor_id,
            actor_role: self.actor_role,
            occurred_at: &occurred_at,
            expected_status: self.expected_status,
            expected_cycle_no: self.expected_cycle_no,
            reason: self.reason,
            source_submission_id: self.source_submission_id.as_deref(),
            source_form_version: self.source_form_version.as_deref(),
        };
        serde_json::to_string(&canonical).expect("DigestInput serialization is infallible")
    }

    /// Lowercase hex SHA-256 of [`DigestInput::canonical_json`].
    pub fn digest_hex(&self) -> String {
        sha256_hex(self.canonical_json().as_bytes())
    }
}

/// Lowercase hex SHA-256 of arbitrary bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for &byte in digest.iter() {
        write!(&mut hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}
