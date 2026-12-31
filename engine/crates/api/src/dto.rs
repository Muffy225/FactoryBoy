//! HTTP request bodies and strict validation into infrastructure commands.
//!
//! Every DTO uses `deny_unknown_fields`. Validation failures are `400
//! invalid_request`; workflow rejections (role/transition/state) are left to
//! the core engine and ledger in the infrastructure layer.

use chrono::{DateTime, NaiveDate, Utc};
use factoryboy_core::{ActorRole, EventType, ReopenReason, TicketStatus};
use factoryboy_infra::{
    AddHolidayCommand, ApiError, BusinessHourEntry, CompletePmItemCommand, CreateAssetCommand,
    CreateFactoryCommand, CreateNotificationRecipientCommand, CreatePmItemCommand,
    CreateTenantCommand, CreateTicketCommand, ListAssetsQuery, ListCursor, ListFactoriesQuery,
    ListNotificationsQuery, ListOwnerSummaryDeliveriesQuery, ListPmItemsQuery, ListTenantsQuery,
    ListTicketsQuery, ReplaceBusinessHoursCommand, ReportSummaryQuery, TransitionCommand,
    UpsertEscalationSettingsCommand, UpsertOwnerSummaryScheduleCommand,
};
use serde::Deserialize;
use uuid::Uuid;

const MAX_NAME_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 500;
/// Default page size for list endpoints.
pub const DEFAULT_LIST_LIMIT: u32 = 50;
/// Minimum page size for list endpoints.
pub const MIN_LIST_LIMIT: u32 = 1;
/// Maximum page size for list endpoints.
pub const MAX_LIST_LIMIT: u32 = 100;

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

fn optional_source_ref(raw: Option<String>, field: &str) -> Result<Option<String>, ApiError> {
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

/// Validates an actor ID: trimmed, 1..=200 non-whitespace characters without
/// control characters. Shared by the HTTP API and the `create-admin` CLI.
pub fn parse_actor_id(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_NAME_CHARS
        || trimmed.chars().any(char::is_control)
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(ApiError::invalid_request(
            "actor_id must be 1..=200 non-whitespace characters without control characters",
        ));
    }
    Ok(trimmed.to_string())
}

/// Resolves the effective workflow role for an authenticated actor in one
/// factory. Actor identity always comes from the bearer token; an optional
/// `actor_id` body field is only checked for agreement, and an optional
/// `actor_role` body field must match a membership held by that actor.
pub fn resolve_lifecycle_role(
    claimed_actor_id: Option<String>,
    requested_role: Option<String>,
    authenticated_actor_id: &str,
    member_roles: &[ActorRole],
) -> Result<ActorRole, ApiError> {
    if let Some(raw_id) = claimed_actor_id.as_deref() {
        let claimed = parse_actor_id(raw_id)?;
        if claimed != authenticated_actor_id {
            return Err(ApiError::forbidden_simple(
                "actor_id does not match the authenticated actor",
            ));
        }
    }
    if let Some(raw) = requested_role {
        let requested = parse_actor_role(&raw)?;
        if !member_roles.contains(&requested) {
            return Err(ApiError::forbidden(
                "actor_role is not held by this actor in this factory",
                serde_json::json!({ "actor_role": raw }),
            ));
        }
        return Ok(requested);
    }
    match member_roles {
        [] => Err(ApiError::forbidden_simple(
            "actor holds no role in this factory",
        )),
        [single] => Ok(*single),
        _ => Err(ApiError::invalid_request(
            "actor_role is required when the actor holds multiple roles in this factory",
        )),
    }
}

fn parse_timestamp(raw: &str, field: &str) -> Result<DateTime<Utc>, ApiError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|parsed| parsed.with_timezone(&Utc))
        .map_err(|_| {
            ApiError::invalid_request(format!(
                "{field} must be a strict RFC 3339 timestamp with a timezone offset"
            ))
        })
}

fn parse_occurred_at(raw: &str) -> Result<DateTime<Utc>, ApiError> {
    parse_timestamp(raw, "occurred_at")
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
    parse_ticket_status_named(raw, "expected_status")
}

fn parse_ticket_status_named(raw: &str, field: &str) -> Result<TicketStatus, ApiError> {
    match raw {
        "New" => Ok(TicketStatus::New),
        "Acknowledged" => Ok(TicketStatus::Acknowledged),
        "Resolved" => Ok(TicketStatus::Resolved),
        "Verified" => Ok(TicketStatus::Verified),
        "Reopened" => Ok(TicketStatus::Reopened),
        _ => Err(ApiError::invalid_request(format!(
            "{field} must be New, Acknowledged, Resolved, Verified, or Reopened"
        ))),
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
    /// Optional actor ID assertion; must match the authenticated token actor.
    #[serde(default)]
    pub actor_id: Option<String>,
    /// Optional role selector; must be a role the actor holds in the factory.
    #[serde(default)]
    pub actor_role: Option<String>,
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
    /// Validates and builds the creation command for a factory scope using
    /// the authenticated actor ID and resolved role.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
        actor_id: String,
        actor_role: ActorRole,
    ) -> Result<CreateTicketCommand, ApiError> {
        let asset_id = Uuid::parse_str(&self.asset_id)
            .map_err(|_| ApiError::invalid_request("asset_id must be a UUID"))?;
        Ok(CreateTicketCommand {
            tenant_id,
            factory_id,
            asset_id,
            event_id: parse_event_id(&self.event_id)?,
            actor_id,
            actor_role,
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

/// Query parameters for `GET .../tickets`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListTicketsParams {
    /// Optional exact status filter; `Closed` is a reporting label, not a status.
    #[serde(default)]
    pub status: Option<String>,
    /// Optional asset UUID filter.
    #[serde(default)]
    pub asset_id: Option<String>,
    /// Optional page size (1..=100; default 50).
    #[serde(default)]
    pub limit: Option<String>,
    /// Optional opaque keyset cursor from a previous page.
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListTicketsParams {
    /// Validates filters, limit, and cursor into a store query.
    pub fn into_query(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<ListTicketsQuery, ApiError> {
        let status = match self.status {
            None => None,
            Some(raw) => Some(parse_ticket_status_named(&raw, "status")?),
        };
        let asset_id = match self.asset_id {
            None => None,
            Some(raw) => Some(
                Uuid::parse_str(&raw)
                    .map_err(|_| ApiError::invalid_request("asset_id must be a UUID"))?,
            ),
        };
        let limit = parse_list_limit(self.limit)?;
        let before = parse_list_cursor(self.cursor)?;
        Ok(ListTicketsQuery {
            tenant_id,
            factory_id,
            status,
            asset_id,
            limit,
            before,
        })
    }
}

fn parse_list_limit(raw: Option<String>) -> Result<u32, ApiError> {
    match raw {
        None => Ok(DEFAULT_LIST_LIMIT),
        Some(raw) => {
            let parsed: u64 = raw.parse().map_err(|_| {
                ApiError::invalid_request(format!(
                    "limit must be an integer between {MIN_LIST_LIMIT} and {MAX_LIST_LIMIT}"
                ))
            })?;
            if parsed < u64::from(MIN_LIST_LIMIT) || parsed > u64::from(MAX_LIST_LIMIT) {
                return Err(ApiError::invalid_request(format!(
                    "limit must be an integer between {MIN_LIST_LIMIT} and {MAX_LIST_LIMIT}"
                )));
            }
            Ok(parsed as u32)
        }
    }
}

fn parse_list_cursor(raw: Option<String>) -> Result<Option<ListCursor>, ApiError> {
    match raw {
        None => Ok(None),
        Some(raw) => Ok(Some(parse_cursor(&raw)?)),
    }
}

/// Encodes a keyset cursor as an opaque URL-safe token.
pub fn encode_cursor(cursor: &ListCursor) -> String {
    format!("v1.{}.{}", cursor.created_at.timestamp_micros(), cursor.id)
}

fn parse_cursor(raw: &str) -> Result<ListCursor, ApiError> {
    let invalid = || ApiError::invalid_request("cursor is invalid");
    let mut parts = raw.split('.');
    let (Some(version), Some(micros), Some(id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid());
    };
    if version != "v1" {
        return Err(invalid());
    }
    let micros: i64 = micros.parse().map_err(|_| invalid())?;
    let created_at = DateTime::<Utc>::from_timestamp_micros(micros).ok_or_else(invalid)?;
    let id = Uuid::parse_str(id).map_err(|_| invalid())?;
    Ok(ListCursor { created_at, id })
}

/// Query parameters for `GET /v1/tenants`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListTenantsParams {
    /// Optional page size (1..=100; default 50).
    #[serde(default)]
    pub limit: Option<String>,
    /// Optional opaque keyset cursor from a previous page.
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListTenantsParams {
    /// Validates limit and cursor into a store query.
    pub fn into_query(self) -> Result<ListTenantsQuery, ApiError> {
        Ok(ListTenantsQuery {
            limit: parse_list_limit(self.limit)?,
            before: parse_list_cursor(self.cursor)?,
        })
    }
}

/// Query parameters for `GET /v1/tenants/{tenant_id}/factories`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListFactoriesParams {
    /// Optional page size (1..=100; default 50).
    #[serde(default)]
    pub limit: Option<String>,
    /// Optional opaque keyset cursor from a previous page.
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListFactoriesParams {
    /// Validates limit and cursor into a store query.
    pub fn into_query(self, tenant_id: Uuid) -> Result<ListFactoriesQuery, ApiError> {
        Ok(ListFactoriesQuery {
            tenant_id,
            limit: parse_list_limit(self.limit)?,
            before: parse_list_cursor(self.cursor)?,
        })
    }
}

/// Query parameters for `GET .../factories/{factory_id}/assets`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListAssetsParams {
    /// Optional page size (1..=100; default 50).
    #[serde(default)]
    pub limit: Option<String>,
    /// Optional opaque keyset cursor from a previous page.
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListAssetsParams {
    /// Validates limit and cursor into a store query.
    pub fn into_query(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<ListAssetsQuery, ApiError> {
        Ok(ListAssetsQuery {
            tenant_id,
            factory_id,
            limit: parse_list_limit(self.limit)?,
            before: parse_list_cursor(self.cursor)?,
        })
    }
}

/// Query parameters for `GET .../assets/by-qr`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetByQrParams {
    /// Exact QR code assigned to an asset in the factory.
    #[serde(default)]
    pub qr_code: Option<String>,
}

impl AssetByQrParams {
    /// Validates the QR code query parameter.
    pub fn into_qr_code(self) -> Result<String, ApiError> {
        let raw = self.qr_code.ok_or_else(|| {
            ApiError::invalid_request("qr_code must be 1..=200 characters after trimming")
        })?;
        trim_non_empty(&raw, "qr_code", MAX_NAME_CHARS)
    }
}

/// Query parameters for `GET .../notifications`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListNotificationsParams {
    /// Optional exact dispatch-state filter.
    #[serde(default)]
    pub state: Option<String>,
    /// Optional ticket UUID filter.
    #[serde(default)]
    pub ticket_id: Option<String>,
    /// Optional page size (1..=100; default 50).
    #[serde(default)]
    pub limit: Option<String>,
    /// Optional opaque keyset cursor from a previous page.
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListNotificationsParams {
    /// Validates filters, limit, and cursor into a store query.
    pub fn into_query(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<ListNotificationsQuery, ApiError> {
        let state = match self.state {
            None => None,
            Some(raw) => Some(parse_notification_state(&raw)?),
        };
        let ticket_id = match self.ticket_id {
            None => None,
            Some(raw) => Some(
                Uuid::parse_str(&raw)
                    .map_err(|_| ApiError::invalid_request("ticket_id must be a UUID"))?,
            ),
        };
        Ok(ListNotificationsQuery {
            tenant_id,
            factory_id,
            state,
            ticket_id,
            limit: parse_list_limit(self.limit)?,
            before: parse_list_cursor(self.cursor)?,
        })
    }
}

fn parse_notification_state(raw: &str) -> Result<String, ApiError> {
    match raw {
        "pending" | "claimed" | "sent" | "retry_scheduled" | "failed_permanent" | "blocked" => {
            Ok(raw.to_string())
        }
        _ => Err(ApiError::invalid_request(
            "state must be pending, claimed, sent, retry_scheduled, failed_permanent, or blocked",
        )),
    }
}

/// `PATCH .../assets/{asset_id}` body for damaged-QR-label replacement.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateAssetQrBody {
    /// Replacement one-to-one QR code within the factory.
    pub qr_code: String,
}

impl UpdateAssetQrBody {
    /// Validates the replacement QR code.
    pub fn into_qr_code(self) -> Result<String, ApiError> {
        trim_non_empty(&self.qr_code, "qr_code", MAX_NAME_CHARS)
    }
}

/// `POST .../notifications/recipients` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateNotificationRecipientBody {
    /// Notification purpose the recipient subscribes to.
    pub purpose: String,
    /// Delivery destination (E.164 phone number in production).
    pub destination: String,
    /// Optional trimmed display name; empty when omitted.
    #[serde(default)]
    pub display_name: Option<String>,
}

impl CreateNotificationRecipientBody {
    /// Validates purpose, destination, and display name into a command.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<CreateNotificationRecipientCommand, ApiError> {
        match self.purpose.as_str() {
            "ticket.new" | "ticket.reopened" | "escalation" => {}
            _ => {
                return Err(ApiError::invalid_request(
                    "purpose must be ticket.new, ticket.reopened, or escalation",
                ))
            }
        }
        let purpose = self.purpose;
        let destination = trim_non_empty(&self.destination, "destination", MAX_NAME_CHARS)?;
        let display_name = trim_optional(&self.display_name, "display_name", MAX_NAME_CHARS)?;
        Ok(CreateNotificationRecipientCommand {
            tenant_id,
            factory_id,
            purpose,
            destination,
            display_name,
        })
    }
}

/// `PUT .../escalation-settings` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpsertEscalationSettingsBody {
    /// Minutes an unacknowledged cycle may stay open before escalation.
    pub threshold_minutes: i32,
    /// Whether the single escalation rule is armed.
    pub enabled: bool,
}

impl UpsertEscalationSettingsBody {
    /// Validates the threshold range into an upsert command.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<UpsertEscalationSettingsCommand, ApiError> {
        if !(1..=10080).contains(&self.threshold_minutes) {
            return Err(ApiError::invalid_request(
                "threshold_minutes must be between 1 and 10080",
            ));
        }
        Ok(UpsertEscalationSettingsCommand {
            tenant_id,
            factory_id,
            threshold_minutes: self.threshold_minutes,
            enabled: self.enabled,
        })
    }
}

/// One business-hour window inside `PUT .../business-hours`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusinessHourEntryBody {
    /// ISO weekday: 1 (Monday) .. 7 (Sunday).
    pub day_of_week: i16,
    /// Minutes from local midnight marking the window start (inclusive).
    pub start_minute: i16,
    /// Minutes from local midnight marking the window end (exclusive).
    pub end_minute: i16,
}

/// `PUT .../business-hours` body: the full replacement set for one factory.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplaceBusinessHoursBody {
    /// Complete window set; an empty list clears all windows.
    pub entries: Vec<BusinessHourEntryBody>,
}

impl ReplaceBusinessHoursBody {
    /// Validates every window and rejects duplicate weekdays.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<ReplaceBusinessHoursCommand, ApiError> {
        let mut entries: Vec<BusinessHourEntry> = Vec::with_capacity(self.entries.len());
        for entry in self.entries {
            if !(1..=7).contains(&entry.day_of_week) {
                return Err(ApiError::invalid_request(
                    "day_of_week must be between 1 (Monday) and 7 (Sunday)",
                ));
            }
            if !(0..=1439).contains(&entry.start_minute) {
                return Err(ApiError::invalid_request(
                    "start_minute must be between 0 and 1439",
                ));
            }
            if !(1..=1440).contains(&entry.end_minute) {
                return Err(ApiError::invalid_request(
                    "end_minute must be between 1 and 1440",
                ));
            }
            if entry.end_minute <= entry.start_minute {
                return Err(ApiError::invalid_request(
                    "end_minute must be greater than start_minute",
                ));
            }
            if entries
                .iter()
                .any(|existing| existing.day_of_week == entry.day_of_week)
            {
                return Err(ApiError::invalid_request(
                    "entries must not repeat a day_of_week",
                ));
            }
            entries.push(BusinessHourEntry {
                day_of_week: entry.day_of_week,
                start_minute: entry.start_minute,
                end_minute: entry.end_minute,
            });
        }
        Ok(ReplaceBusinessHoursCommand {
            tenant_id,
            factory_id,
            entries,
        })
    }
}

/// `POST .../holidays` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddHolidayBody {
    /// Factory-local holiday date (`YYYY-MM-DD`).
    pub holiday_date: String,
    /// Optional trimmed note; empty when omitted.
    #[serde(default)]
    pub note: Option<String>,
}

impl AddHolidayBody {
    /// Validates the date and note into a command.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<AddHolidayCommand, ApiError> {
        let holiday_date = parse_holiday_date(&self.holiday_date)?;
        let note = trim_optional(&self.note, "note", MAX_NAME_CHARS)?;
        Ok(AddHolidayCommand {
            tenant_id,
            factory_id,
            holiday_date,
            note,
        })
    }
}

/// Parses a strict `YYYY-MM-DD` factory-local date.
pub fn parse_holiday_date(raw: &str) -> Result<NaiveDate, ApiError> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d")
        .map_err(|_| ApiError::invalid_request("holiday_date must be a valid YYYY-MM-DD date"))
}

/// Default number of rows leased per claim call.
pub const DEFAULT_CLAIM_LIMIT: u32 = 20;
/// Minimum number of rows leased per claim call.
pub const MIN_CLAIM_LIMIT: u32 = 1;
/// Maximum number of rows leased per claim call.
pub const MAX_CLAIM_LIMIT: u32 = 100;
/// Default claim lease duration in seconds.
pub const DEFAULT_LEASE_SECONDS: u32 = 60;
/// Minimum claim lease duration in seconds.
pub const MIN_LEASE_SECONDS: u32 = 1;
/// Maximum claim lease duration in seconds.
pub const MAX_LEASE_SECONDS: u32 = 600;

/// `POST .../notifications/claim` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimNotificationsBody {
    /// Maximum number of rows to lease (1..=100; default 20).
    #[serde(default)]
    pub limit: Option<u32>,
    /// Lease duration in seconds (1..=600; default 60). A row whose lease
    /// expires without an outcome becomes claimable again.
    #[serde(default)]
    pub lease_seconds: Option<u32>,
}

impl ClaimNotificationsBody {
    /// Validates the claim parameters.
    pub fn into_parts(self) -> Result<(u32, u32), ApiError> {
        let limit = match self.limit {
            None => DEFAULT_CLAIM_LIMIT,
            Some(value) if (MIN_CLAIM_LIMIT..=MAX_CLAIM_LIMIT).contains(&value) => value,
            Some(_) => return Err(ApiError::invalid_request("limit must be between 1 and 100")),
        };
        let lease_seconds = match self.lease_seconds {
            None => DEFAULT_LEASE_SECONDS,
            Some(value) if (MIN_LEASE_SECONDS..=MAX_LEASE_SECONDS).contains(&value) => value,
            Some(_) => {
                return Err(ApiError::invalid_request(
                    "lease_seconds must be between 1 and 600",
                ))
            }
        };
        Ok((limit, lease_seconds))
    }
}

/// `POST .../notifications/{outbox_id}/outcome` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchOutcomeBody {
    /// Dispatch result: `sent`, `retry`, or `failed_permanent`.
    pub result: String,
    /// Optional sanitized error; ignored only for `sent`-with-error, which
    /// is rejected. Trimmed to 1..=500 characters when present.
    #[serde(default)]
    pub error: Option<String>,
}

impl DispatchOutcomeBody {
    /// Validates the result and error into store inputs.
    pub fn into_parts(self) -> Result<(String, Option<String>), ApiError> {
        match self.result.as_str() {
            "sent" | "retry" | "failed_permanent" => {}
            _ => {
                return Err(ApiError::invalid_request(
                    "result must be sent, retry, or failed_permanent",
                ))
            }
        }
        let result = self.result;
        let error = match self.error {
            None => None,
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().count() > 500 {
                    return Err(ApiError::invalid_request(
                        "error must be 0..=500 characters after trimming",
                    ));
                } else if trimmed.chars().any(|ch| ch.is_control()) {
                    return Err(ApiError::invalid_request(
                        "error must not contain control characters",
                    ));
                } else {
                    Some(trimmed.to_string())
                }
            }
        };
        if result == "sent" && error.is_some() {
            return Err(ApiError::invalid_request(
                "error must not be provided when result is sent",
            ));
        }
        Ok((result, error))
    }
}

/// Trims an optional free-text field that may legitimately be empty.
fn trim_optional(raw: &Option<String>, field: &str, max_chars: usize) -> Result<String, ApiError> {
    match raw {
        None => Ok(String::new()),
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.chars().count() > max_chars {
                return Err(ApiError::invalid_request(format!(
                    "{field} must be 0..={max_chars} characters after trimming"
                )));
            }
            Ok(trimmed.to_string())
        }
    }
}

/// Strict date parser for PM and schedule dates (YYYY-MM-DD).
fn parse_iso_date(raw: &str, field: &str) -> Result<NaiveDate, ApiError> {
    let trimmed = raw.trim();
    if trimmed.len() != 10 {
        return Err(ApiError::invalid_request(format!(
            "{field} must be a strict YYYY-MM-DD date"
        )));
    }
    NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        .map_err(|_| ApiError::invalid_request(format!("{field} must be a strict YYYY-MM-DD date")))
}

fn trim_person_ref(raw: &str, field: &str) -> Result<String, ApiError> {
    let trimmed = trim_non_empty(raw, field, MAX_NAME_CHARS)?;
    if trimmed.chars().any(char::is_control) {
        return Err(ApiError::invalid_request(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok(trimmed)
}

/// `POST .../pm-items` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatePmItemBody {
    /// Asset UUID the checklist item belongs to.
    pub asset_id: String,
    /// Checklist item description.
    pub description: String,
    /// Manually set due date (YYYY-MM-DD).
    pub due_date: String,
    /// Optional note.
    #[serde(default)]
    pub note: Option<String>,
}

impl CreatePmItemBody {
    /// Validates into a create-PM-item command.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<CreatePmItemCommand, ApiError> {
        let asset_id = Uuid::parse_str(&self.asset_id)
            .map_err(|_| ApiError::invalid_request("asset_id must be a UUID"))?;
        Ok(CreatePmItemCommand {
            tenant_id,
            factory_id,
            asset_id,
            description: trim_non_empty(&self.description, "description", MAX_NAME_CHARS)?,
            due_date: parse_iso_date(&self.due_date, "due_date")?,
            note: trim_optional(&self.note, "note", MAX_DESCRIPTION_CHARS)?,
        })
    }
}

/// `POST .../pm-items/{pm_item_id}/complete` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletePmItemBody {
    /// Completion date (YYYY-MM-DD).
    pub completed_on: String,
    /// Person/actor reference who completed the item.
    pub completed_by: String,
    /// Optional replacement note.
    #[serde(default)]
    pub note: Option<String>,
}

impl CompletePmItemBody {
    /// Validates into a complete-PM-item command.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
        pm_item_id: Uuid,
    ) -> Result<CompletePmItemCommand, ApiError> {
        let note = match self.note {
            None => None,
            Some(raw) => Some(trim_optional(&Some(raw), "note", MAX_DESCRIPTION_CHARS)?),
        };
        Ok(CompletePmItemCommand {
            tenant_id,
            factory_id,
            pm_item_id,
            completed_on: parse_iso_date(&self.completed_on, "completed_on")?,
            completed_by: trim_person_ref(&self.completed_by, "completed_by")?,
            note,
        })
    }
}

/// Query parameters for `GET .../pm-items`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListPmItemsParams {
    /// Optional status/overdue filter: not_done, done, or overdue.
    #[serde(default)]
    pub status: Option<String>,
    /// Optional asset UUID filter.
    #[serde(default)]
    pub asset_id: Option<String>,
    /// Optional page size (1..=100; default 50).
    #[serde(default)]
    pub limit: Option<String>,
    /// Optional opaque keyset cursor.
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListPmItemsParams {
    /// Validates filters into a PM-item list query.
    pub fn into_query(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<ListPmItemsQuery, ApiError> {
        let status = match self.status.as_deref() {
            None => None,
            Some(value @ ("not_done" | "done" | "overdue")) => Some(value.to_string()),
            Some(_) => {
                return Err(ApiError::invalid_request(
                    "status must be not_done, done, or overdue",
                ))
            }
        };
        let asset_id = match self.asset_id {
            None => None,
            Some(raw) => Some(
                Uuid::parse_str(&raw)
                    .map_err(|_| ApiError::invalid_request("asset_id must be a UUID"))?,
            ),
        };
        Ok(ListPmItemsQuery {
            tenant_id,
            factory_id,
            status,
            asset_id,
            limit: parse_list_limit(self.limit)?,
            before: parse_list_cursor(self.cursor)?,
        })
    }
}

/// `PUT .../reports/summary/schedule` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpsertOwnerSummaryScheduleBody {
    /// Days between assembled deliveries (1..=90).
    pub cadence_days: i64,
    /// Reporting lookback window in days (1..=3650).
    pub lookback_days: i64,
    /// Whether the cadence worker generates deliveries.
    pub enabled: bool,
}

impl UpsertOwnerSummaryScheduleBody {
    /// Validates into an upsert-schedule command.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<UpsertOwnerSummaryScheduleCommand, ApiError> {
        if !(1..=90).contains(&self.cadence_days) {
            return Err(ApiError::invalid_request(
                "cadence_days must be an integer between 1 and 90",
            ));
        }
        if !(1..=3650).contains(&self.lookback_days) {
            return Err(ApiError::invalid_request(
                "lookback_days must be an integer between 1 and 3650",
            ));
        }
        Ok(UpsertOwnerSummaryScheduleCommand {
            tenant_id,
            factory_id,
            cadence_days: self.cadence_days as i32,
            lookback_days: self.lookback_days as i32,
            enabled: self.enabled,
        })
    }
}

/// Query parameters for `GET .../reports/summary/deliveries`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListOwnerSummaryDeliveriesParams {
    /// Optional page size (1..=100; default 20).
    #[serde(default)]
    pub limit: Option<String>,
    /// Optional opaque keyset cursor.
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListOwnerSummaryDeliveriesParams {
    /// Validates paging into a delivery-list query.
    pub fn into_query(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<ListOwnerSummaryDeliveriesQuery, ApiError> {
        Ok(ListOwnerSummaryDeliveriesQuery {
            tenant_id,
            factory_id,
            limit: parse_list_limit(self.limit)?,
            before: parse_list_cursor(self.cursor)?,
        })
    }
}

/// Query parameters for `GET .../reports/summary`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportSummaryParams {
    /// Optional point-in-time RFC 3339 timestamp; defaults to server now.
    #[serde(default)]
    pub as_of: Option<String>,
    /// Required reporting lookback window in days (1..=3650). The window is
    /// agreed at onboarding, so no default is assumed.
    pub lookback_days: String,
}

impl ReportSummaryParams {
    /// Validates the window and point-in-time into a store query.
    pub fn into_query(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<ReportSummaryQuery, ApiError> {
        let lookback_days: u64 = self.lookback_days.parse().map_err(|_| {
            ApiError::invalid_request("lookback_days must be an integer between 1 and 3650")
        })?;
        if !(1..=3650).contains(&lookback_days) {
            return Err(ApiError::invalid_request(
                "lookback_days must be an integer between 1 and 3650",
            ));
        }
        let as_of = match self.as_of {
            None => Utc::now(),
            Some(raw) => parse_timestamp(&raw, "as_of")?,
        };
        Ok(ReportSummaryQuery {
            tenant_id,
            factory_id,
            as_of,
            lookback_days: lookback_days as u32,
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
    /// Optional actor ID assertion; must match the authenticated token actor.
    #[serde(default)]
    pub actor_id: Option<String>,
    /// Optional role selector; must be a role the actor holds in the factory.
    #[serde(default)]
    pub actor_role: Option<String>,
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
    /// Validates and builds the transition command for a ticket scope using
    /// the authenticated actor ID and resolved role.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
        ticket_id: Uuid,
        actor_id: String,
        actor_role: ActorRole,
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
            actor_id,
            actor_role,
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

/// `POST /v1/auth/bootstrap` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootstrapBody {
    /// Actor ID for the bootstrap platform administrator.
    pub actor_id: String,
    /// Optional display name.
    #[serde(default)]
    pub display_name: Option<String>,
}

impl BootstrapBody {
    /// Validates the actor ID and optional display name.
    pub fn into_parts(self) -> Result<(String, Option<String>), ApiError> {
        Ok((
            parse_actor_id(&self.actor_id)?,
            optional_source_ref(self.display_name, "display_name")?,
        ))
    }
}

/// `POST /v1/actors` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateActorBody {
    /// Unique actor ID.
    pub actor_id: String,
    /// Optional display name.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Whether the actor is a platform administrator.
    #[serde(default)]
    pub is_admin: bool,
}

impl CreateActorBody {
    /// Validates actor fields.
    pub fn into_parts(self) -> Result<(String, Option<String>, bool), ApiError> {
        Ok((
            parse_actor_id(&self.actor_id)?,
            optional_source_ref(self.display_name, "display_name")?,
            self.is_admin,
        ))
    }
}

/// `POST .../memberships` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MembershipBody {
    /// Actor receiving or losing the role.
    pub actor_id: String,
    /// Workflow role name.
    pub role: String,
}

impl MembershipBody {
    /// Validates actor ID and workflow role.
    pub fn into_parts(self) -> Result<(String, ActorRole), ApiError> {
        Ok((
            parse_actor_id(&self.actor_id)?,
            parse_actor_role(&self.role)?,
        ))
    }
}

/// Maximum accepted ODK submission reference length. The derived event ID is
/// `odk:{submission_id}`, so the submission ID is capped at 196 characters to
/// stay within the 200-character event-ID bound.
const MAX_ODK_SUBMISSION_ID_CHARS: usize = 196;

fn parse_odk_submission_id(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    let valid_chars = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
    if trimmed.is_empty() || trimmed.chars().count() > MAX_ODK_SUBMISSION_ID_CHARS || !valid_chars {
        return Err(ApiError::invalid_request(
            "submission_id must be 1..=196 characters of [A-Za-z0-9._:-]",
        ));
    }
    Ok(trimmed.to_string())
}

fn parse_form_version(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_NAME_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(ApiError::invalid_request(
            "form_version must be 1..=200 characters without control characters",
        ));
    }
    Ok(trimmed.to_string())
}

/// Validates the optional ODK `reporter` code. A missing or blank value is
/// `None`; otherwise the code must be 1..=200 non-whitespace characters
/// without control characters (the same rules as an actor ID).
pub fn parse_odk_reporter(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_NAME_CHARS
        || trimmed.chars().any(char::is_control)
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(ApiError::invalid_request(
            "reporter must be 1..=200 non-whitespace characters without control characters",
        ));
    }
    Ok(Some(trimmed.to_string()))
}

/// `POST .../ingest/odk/submissions` body.
///
/// Dedicated ingestion boundary for n8n-forwarded ODK Collect breakdown
/// submissions. Raw evidence (answers, photos, device metadata) stays in ODK
/// Central; this endpoint accepts only the minimal ticket-creation references
/// and rejects every other field via `deny_unknown_fields`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OdkSubmissionIngestBody {
    /// ODK submission instance ID, stored as the source submission reference.
    pub submission_id: String,
    /// ODK form version marker, stored as the source form version.
    pub form_version: String,
    /// Asset UUID resolved from the scanned QR code via the directory API.
    pub asset_id: String,
    /// RFC 3339 event time with timezone.
    pub occurred_at: String,
    /// Optional actor ID assertion; must match the authenticated token actor.
    #[serde(default)]
    pub actor_id: Option<String>,
    /// Optional role selector; must be a role the actor holds in the factory.
    #[serde(default)]
    pub actor_role: Option<String>,
    /// Optional ODK `reporter` code mapped to an engine actor ID. Only an
    /// actor flagged as an ingest service may attribute the ticket to a
    /// different reporter actor.
    #[serde(default)]
    pub reporter: Option<String>,
}

impl OdkSubmissionIngestBody {
    /// Validates and builds the ticket-creation command. The event ID is
    /// derived deterministically from the submission ID
    /// (`odk:{submission_id}`) so a redelivered submission replays
    /// idempotently, and the submission ID and form version are recorded as
    /// source references.
    pub fn into_command(
        self,
        tenant_id: Uuid,
        factory_id: Uuid,
        actor_id: String,
        actor_role: ActorRole,
    ) -> Result<CreateTicketCommand, ApiError> {
        let submission_id = parse_odk_submission_id(&self.submission_id)?;
        let form_version = parse_form_version(&self.form_version)?;
        let asset_id = Uuid::parse_str(&self.asset_id)
            .map_err(|_| ApiError::invalid_request("asset_id must be a UUID"))?;
        let occurred_at = parse_occurred_at(&self.occurred_at)?;
        Ok(CreateTicketCommand {
            tenant_id,
            factory_id,
            asset_id,
            event_id: format!("odk:{submission_id}"),
            actor_id,
            actor_role,
            occurred_at,
            source_submission_id: Some(submission_id),
            source_form_version: Some(form_version),
        })
    }
}
