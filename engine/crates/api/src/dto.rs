//! HTTP request bodies and strict validation into infrastructure commands.
//!
//! Every DTO uses `deny_unknown_fields`. Validation failures are `400
//! invalid_request`; workflow rejections (role/transition/state) are left to
//! the core engine and ledger in the infrastructure layer.

use chrono::{DateTime, Utc};
use factoryboy_core::{ActorRole, EventType, ReopenReason, TicketStatus};
use factoryboy_infra::{
    ApiError, CreateAssetCommand, CreateFactoryCommand, CreateTenantCommand,
    CreateTicketCommand, TransitionCommand,
};
use serde::Deserialize;
use uuid::Uuid;

const MAX_NAME_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 500;

fn trim_non_empty(raw: &str, field: &str, max_chars: usize) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if trimmed.is_empty() || len > max_chars {
        return Err(ApiError::invalid_request(format!(
            "{field} must be 1..={max_chars} characters after trimming"
        )));
    }
    Ok(trimmed.to_string())
}

fn optional_source_ref(
    raw: Option<String>,
    field: &str,
) -> Result<Option<String>, ApiError> {
    match raw {
        None => Ok(None),
        Some(value) => {
            let trimmed = value.trim();
            let len = trimmed.chars().count();
            if trimmed.is_empty() || len > MAX_NAME_CHARS {
                return Err(ApiError::invalid_request(format!(
                    "{field} must be 1..={MAX_NAME_CHARS} characters when present"
                )));
            }
            Ok(Some(trimmed.to_string()))
        }
    }
}

fn optional_description(raw: Option<String>) -> Result<Option<String>, ApiError> {
    match raw {
        None => Ok(None),
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else if trimmed.chars().count() > MAX_DESCRIPTION_CHARS {
                Err(ApiError::invalid_request(
                    "description must be at most 500 characters",
                ))
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
    }
}

fn parse_event_id(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    let valid_chars = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
    if trimmed.is_empty() || trimmed.chars().count() > MAX_NAME_CHARS || !valid_chars {
        return Err(ApiError::invalid_request(
            "event_id must be 1..=200 characters of [A-Za-z0-9._:-]",
        ));
    }
    Ok(trimmed.to_string())
}

fn parse_actor_id(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_NAME_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(ApiError::invalid_request(
            "actor_id must be 1..=200 characters without control characters",
        ));
    }
    Ok(trimmed.to_string())
}

fn parse_occurred_at(raw: &str) -> Result<DateTime<Utc>, ApiError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|parsed| parsed.with_timezone(&Utc))
        .map_err(|_| {
            ApiError::invalid_request(
                "occurred_at must be a strict RFC 3339 timestamp with a timezone offset",
            )
        })
}

fn parse_actor_role(raw: &str) -> Result<ActorRole, ApiError> {
    match raw {
        "operator_reporter" => Ok(ActorRole::OperatorReporter),
        "supervisor_technician" => Ok(ActorRole::SupervisorTechnician),
        "owner_manager" => Ok(ActorRole::OwnerManager),
        _ => Err(ApiError::invalid_request(
            "actor_role must be operator_reporter, supervisor_technician, or owner_manager",
        )),
    }
}

fn parse_ticket_status(raw: &str) -> Result<TicketStatus, ApiError> {
    match raw {
        "New" => Ok(TicketStatus::New),
        "Acknowledged" => Ok(TicketStatus::Acknowledged),
        "Resolved" => Ok(TicketStatus::Resolved),
        "Verified" => Ok(TicketStatus::Verified),
        "Reopened" => Ok(TicketStatus::Reopened),
        _ => Err(ApiError::invalid_request(
            "expected_status must be New, Acknowledged, Resolved, Verified, or Reopened",
        )),
    }
}

fn parse_transition_event_type(raw: &str) -> Result<EventType, ApiError> {
    match raw {
        "ticket.acknowledged" => Ok(EventType::Acknowledged),
        "ticket.resolved" => Ok(EventType::Resolved),
        "ticket.verified" => Ok(EventType::Verified),
        "ticket.still_down" => Ok(EventType::StillDown),
        "ticket.reopened" => Ok(EventType::Reopened),
        _ => Err(ApiError::invalid_request(
            "event_type must be ticket.acknowledged, ticket.resolved, ticket.verified, ticket.still_down, or ticket.reopened",
        )),
    }
}

fn parse_reason(
    event_type: EventType,
    raw: Option<String>,
) -> Result<Option<ReopenReason>, ApiError> {
    match event_type {
        EventType::Reopened => match raw.as_deref() {
            Some("failed_verification") => Ok(Some(ReopenReason::FailedVerification)),
            Some("recurrence") => Ok(Some(ReopenReason::Recurrence)),
            _ => Err(ApiError::invalid_request(
                "reason must be failed_verification or recurrence for ticket.reopened",
            )),
        },
        _ => match raw {
            None => Ok(None),
            Some(_) => Err(ApiError::invalid_request(
                "reason must be absent or null for this event_type",
            )),
        },
    }
}

/// `POST /v1/tenants` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateTenantBody {
    /// Tenant name.
    pub name: String,
}

impl CreateTenantBody {
    /// Validates and builds the command.
    pub fn into_command(self) -> Result<CreateTenantCommand, ApiError> {
        Ok(CreateTenantCommand {
            name: trim_non_empty(&self.name, "name", MAX_NAME_CHARS)?,
        })
    }
}

/// `POST /v1/tenants/{tenant_id}/factories` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateFactoryBody {
    /// Factory name.
    pub name: String,
    /// IANA timezone name.
    pub timezone: String,
    /// Configured language.
    pub language: String,
    /// Optional ISO 4217 currency code; defaults to INR.
    #[serde(default)]
    pub currency: Option<String>,
}

impl CreateFactoryBody {
    /// Validates and builds the command for a tenant.
    pub fn into_command(self, tenant_id: Uuid) -> Result<CreateFactoryCommand, ApiError> {
        let raw_currency = self.currency.unwrap_or_else(|| "INR".to_string());
        let currency = raw_currency.trim().to_ascii_uppercase();
        if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(ApiError::invalid_request(
                "currency must be exactly three ASCII letters",
            ));
        }
        Ok(CreateFactoryCommand {
            tenant_id,
            name: trim_non_empty(&self.name, "name", MAX_NAME_CHARS)?,
            timezone: trim_non_empty(&self.timezone, "timezone", MAX_NAME_CHARS)?,
            language: trim_non_empty(&self.language, "language", MAX_NAME_CHARS)?,
            currency,
        })
    }
}

/// `POST /v1/tenants/{tenant_id}/factories/{factory_id}/assets` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAssetBody {
    /// Asset name.
    pub name: String,
    /// Optional asset description.
    #[serde(default)]
    pub description: Option<String>,
    /// Production line.
    pub line: String,
    /// Physical location.
    pub location: String,
    /// Criticality label.
    pub criticality: String,
    /// One-to-one QR code within the factory.
    pub qr_code: String,
}

impl CreateAssetBody {
    /// Validates and builds the command for a factory scope.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<CreateAssetCommand, ApiError> {
        Ok(CreateAssetCommand {
            tenant_id,
            factory_id,
            name: trim_non_empty(&self.name, "name", MAX_NAME_CHARS)?,
            description: optional_description(self.description)?,
            line: trim_non_empty(&self.line, "line", MAX_NAME_CHARS)?,
            location: trim_non_empty(&self.location, "location", MAX_NAME_CHARS)?,
            criticality: trim_non_empty(&self.criticality, "criticality", MAX_NAME_CHARS)?,
            qr_code: trim_non_empty(&self.qr_code, "qr_code", MAX_NAME_CHARS)?,
        })
    }
}

/// `POST .../tickets` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateTicketBody {
    /// Globally unique event ID.
    pub event_id: String,
    /// Asset UUID string.
    pub asset_id: String,
    /// Caller-claimed actor ID.
    pub actor_id: String,
    /// Caller-claimed role.
    pub actor_role: String,
    /// RFC 3339 event time with timezone.
    pub occurred_at: String,
    /// Optional source submission reference.
    #[serde(default)]
    pub source_submission_id: Option<String>,
    /// Optional source form version reference.
    #[serde(default)]
    pub source_form_version: Option<String>,
}

impl CreateTicketBody {
    /// Validates and builds the creation command for a factory scope.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<CreateTicketCommand, ApiError> {
        let asset_id = Uuid::parse_str(&self.asset_id)
            .map_err(|_| ApiError::invalid_request("asset_id must be a UUID"))?;
        Ok(CreateTicketCommand {
            tenant_id,
            factory_id,
            asset_id,
            event_id: parse_event_id(&self.event_id)?,
            actor_id: parse_actor_id(&self.actor_id)?,
            actor_role: parse_actor_role(&self.actor_role)?,
            occurred_at: parse_occurred_at(&self.occurred_at)?,
            source_submission_id: optional_source_ref(
                self.source_submission_id,
                "source_submission_id",
            )?,
            source_form_version: optional_source_ref(
                self.source_form_version,
                "source_form_version",
            )?,
        })
    }
}

/// `POST .../tickets/{ticket_id}/transitions` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransitionBody {
    /// Globally unique event ID.
    pub event_id: String,
    /// Transition event type.
    pub event_type: String,
    /// Caller-claimed actor ID.
    pub actor_id: String,
    /// Caller-claimed role.
    pub actor_role: String,
    /// RFC 3339 event time with timezone.
    pub occurred_at: String,
    /// Expected current status.
    pub expected_status: String,
    /// Expected current cycle number.
    pub expected_cycle_no: i64,
    /// Reopen reason; only for `ticket.reopened`.
    #[serde(default)]
    pub reason: Option<String>,
    /// Optional source submission reference.
    #[serde(default)]
    pub source_submission_id: Option<String>,
    /// Optional source form version reference.
    #[serde(default)]
    pub source_form_version: Option<String>,
}

impl TransitionBody {
    /// Validates and builds the transition command for a ticket scope.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<TransitionCommand, ApiError> {
        let event_type = parse_transition_event_type(&self.event_type)?;
        let expected_status = parse_ticket_status(&self.expected_status)?;
        if self.expected_cycle_no < 1 || self.expected_cycle_no > i64::from(i32::MAX) {
            return Err(ApiError::invalid_request(
                "expected_cycle_no must be an integer between 1 and 2147483647",
            ));
        }
        let expected_cycle_no = self.expected_cycle_no as u32;
        let reason = parse_reason(event_type, self.reason)?;
        Ok(TransitionCommand {
            tenant_id,
            factory_id,
            ticket_id,
            event_id: parse_event_id(&self.event_id)?,
            event_type,
            actor_id: parse_actor_id(&self.actor_id)?,
            actor_role: parse_actor_role(&self.actor_role)?,
            occurred_at: parse_occurred_at(&self.occurred_at)?,
            expected_status,
            expected_cycle_no,
            reason,
            source_submission_id: optional_source_ref(
                self.source_submission_id,
                "source_submission_id",
            )?,
            source_form_version: optional_source_ref(
                self.source_form_version,
                "source_form_version",
            )?,
        })
    }
}
