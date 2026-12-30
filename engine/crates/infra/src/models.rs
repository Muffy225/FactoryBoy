//! Wire and persistence models for the FactoryBoy engine infrastructure.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;


/// Result of a lifecycle command. `body` never includes the `replayed` field;
/// the HTTP layer adds it for applied responses. `http_status` is the status
/// for this response (201 on first creation, 200 on transition and replays).
#[derive(Debug, Clone)]
pub struct CommandResponse {
    /// HTTP status code to return.
    pub http_status: u16,
    /// JSON response body without the `replayed` field.
    pub body: Value,
    /// True when served from a prior ledger record or the Redis cache.
    pub replayed: bool,
}

/// Tenant creation input after HTTP validation.
#[derive(Debug, Clone)]
pub struct CreateTenantCommand {
    /// Trimmed tenant name.
    pub name: String,
}

/// Factory creation input after HTTP validation.
#[derive(Debug, Clone)]
pub struct CreateFactoryCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Trimmed factory name.
    pub name: String,
    /// Per-factory IANA timezone name.
    pub timezone: String,
    /// Configured pilot language.
    pub language: String,
    /// Normalized uppercase three-letter currency code.
    pub currency: String,
}

/// Asset creation input after HTTP validation.
#[derive(Debug, Clone)]
pub struct CreateAssetCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Trimmed asset name.
    pub name: String,
    /// Optional trimmed description; empty input is normalized to `None`.
    pub description: Option<String>,
    /// Trimmed production line name.
    pub line: String,
    /// Trimmed physical location.
    pub location: String,
    /// Trimmed criticality label.
    pub criticality: String,
    /// Trimmed one-to-one QR code mapping within the factory.
    pub qr_code: String,
}

/// Ticket creation input after HTTP validation and trimming.
#[derive(Debug, Clone)]
pub struct CreateTicketCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Asset the ticket is raised against.
    pub asset_id: Uuid,
    /// Durable globally unique event identifier.
    pub event_id: String,
    /// Caller-claimed actor identifier.
    pub actor_id: String,
    /// Caller-claimed workflow role.
    pub actor_role: factoryboy_core::ActorRole,
    /// Normalized UTC event time.
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    /// Optional ODK/source submission reference.
    pub source_submission_id: Option<String>,
    /// Optional source form version reference.
    pub source_form_version: Option<String>,
}

/// Ticket transition input after HTTP validation and trimming.
#[derive(Debug, Clone)]
pub struct TransitionCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Ticket being transitioned.
    pub ticket_id: Uuid,
    /// Durable globally unique event identifier.
    pub event_id: String,
    /// Transition event type (never `ticket.created`).
    pub event_type: factoryboy_core::EventType,
    /// Caller-claimed actor identifier.
    pub actor_id: String,
    /// Caller-claimed workflow role.
    pub actor_role: factoryboy_core::ActorRole,
    /// Normalized UTC event time.
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    /// Status the caller expects the ticket to be in.
    pub expected_status: factoryboy_core::TicketStatus,
    /// Cycle number the caller expects the ticket to be in.
    pub expected_cycle_no: u32,
    /// Reason supplied for `ticket.reopened`; `None` for all other events.
    pub reason: Option<factoryboy_core::ReopenReason>,
    /// Optional ODK/source submission reference.
    pub source_submission_id: Option<String>,
    /// Optional source form version reference.
    pub source_form_version: Option<String>,
}

/// Tenant API representation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TenantRecord {
    /// Tenant UUID.
    pub id: Uuid,
    /// Tenant name.
    pub name: String,
    /// RFC 3339 UTC creation timestamp.
    pub created_at: String,
}

/// Factory API representation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FactoryRecord {
    /// Factory UUID.
    pub id: Uuid,
    /// Tenant UUID.
    pub tenant_id: Uuid,
    /// Factory name.
    pub name: String,
    /// IANA timezone name.
    pub timezone: String,
    /// Configured language.
    pub language: String,
    /// Three-letter currency code.
    pub currency: String,
    /// RFC 3339 UTC creation timestamp.
    pub created_at: String,
}

/// Asset API representation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssetRecord {
    /// Asset UUID.
    pub id: Uuid,
    /// Tenant UUID.
    pub tenant_id: Uuid,
    /// Factory UUID.
    pub factory_id: Uuid,
    /// Asset name.
    pub name: String,
    /// Optional asset description.
    pub description: Option<String>,
    /// Production line.
    pub line: String,
    /// Physical location.
    pub location: String,
    /// Criticality label.
    pub criticality: String,
    /// One-to-one QR code for this asset in the factory.
    pub qr_code: String,
    /// RFC 3339 UTC creation timestamp.
    pub created_at: String,
}

/// One lifecycle cycle of a ticket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CycleSnapshot {
    /// Cycle number starting at 1.
    pub cycle_no: i32,
    /// RFC 3339 UTC cycle opened time.
    pub opened_at: String,
    /// RFC 3339 UTC acknowledgement time, if acknowledged.
    pub acknowledged_at: Option<String>,
    /// RFC 3339 UTC resolution time, if resolved.
    pub resolved_at: Option<String>,
    /// RFC 3339 UTC verification time, if verified.
    pub verified_at: Option<String>,
    /// RFC 3339 UTC time this cycle was ended by a reopen/still-down, if any.
    pub ended_at: Option<String>,
    /// End reason, if the cycle ended.
    pub ended_reason: Option<String>,
}

/// Canonical ticket state snapshot returned by creation, transition, and GET.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TicketSnapshot {
    /// Ticket UUID.
    pub id: String,
    /// Tenant UUID.
    pub tenant_id: String,
    /// Factory UUID.
    pub factory_id: String,
    /// Asset UUID.
    pub asset_id: String,
    /// Current workflow status.
    pub status: String,
    /// Current cycle number.
    pub cycle_no: i32,
    /// Ticket version, incremented by each applied transition.
    pub version: i32,
    /// RFC 3339 UTC creation timestamp (creation event time).
    pub created_at: String,
    /// RFC 3339 UTC last applied transition time.
    pub updated_at: String,
    /// All cycles in ascending cycle order.
    pub cycles: Vec<CycleSnapshot>,
}

/// Keyset position for list endpoints (`created_at DESC, id DESC`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListCursor {
    /// Creation timestamp of the last row of the previous page.
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// UUID of the last row of the previous page.
    pub id: Uuid,
}

/// Query input for listing tickets in one factory scope.
#[derive(Debug, Clone)]
pub struct ListTicketsQuery {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Optional exact status filter.
    pub status: Option<factoryboy_core::TicketStatus>,
    /// Optional asset filter.
    pub asset_id: Option<Uuid>,
    /// Page size, 1..=100 (validated by the HTTP layer).
    pub limit: u32,
    /// Exclusive keyset position; rows at or after the cursor are excluded.
    pub before: Option<ListCursor>,
}

/// Ticket summary returned by the list endpoint (no cycle history).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TicketSummary {
    /// Ticket UUID string.
    pub id: String,
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// Asset UUID string.
    pub asset_id: String,
    /// Current workflow status.
    pub status: String,
    /// Current cycle number.
    pub cycle_no: i32,
    /// Ticket version, incremented by each applied transition.
    pub version: i32,
    /// RFC 3339 UTC creation timestamp (creation event time).
    pub created_at: String,
    /// RFC 3339 UTC last applied transition time.
    pub updated_at: String,
}

/// One page of tickets plus the keyset position of the next page, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketListPage {
    /// Tickets ordered by `created_at DESC, id DESC`.
    pub tickets: Vec<TicketSummary>,
    /// Cursor for the next page; `None` when this page is the last.
    pub next_before: Option<ListCursor>,
}

/// Query input for listing tenants.
#[derive(Debug, Clone)]
pub struct ListTenantsQuery {
    /// Page size, 1..=100 (validated by the HTTP layer).
    pub limit: u32,
    /// Exclusive keyset position; rows at or after the cursor are excluded.
    pub before: Option<ListCursor>,
}

/// One page of tenants plus the keyset position of the next page, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantListPage {
    /// Tenants ordered by `created_at DESC, id DESC`.
    pub tenants: Vec<TenantRecord>,
    /// Cursor for the next page; `None` when this page is the last.
    pub next_before: Option<ListCursor>,
}

/// Query input for listing factories in one tenant.
#[derive(Debug, Clone)]
pub struct ListFactoriesQuery {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Page size, 1..=100 (validated by the HTTP layer).
    pub limit: u32,
    /// Exclusive keyset position; rows at or after the cursor are excluded.
    pub before: Option<ListCursor>,
}

/// One page of factories plus the keyset position of the next page, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryListPage {
    /// Factories ordered by `created_at DESC, id DESC`.
    pub factories: Vec<FactoryRecord>,
    /// Cursor for the next page; `None` when this page is the last.
    pub next_before: Option<ListCursor>,
}

/// Query input for listing assets in one factory.
#[derive(Debug, Clone)]
pub struct ListAssetsQuery {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Page size, 1..=100 (validated by the HTTP layer).
    pub limit: u32,
    /// Exclusive keyset position; rows at or after the cursor are excluded.
    pub before: Option<ListCursor>,
}

/// One page of assets plus the keyset position of the next page, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetListPage {
    /// Assets ordered by `created_at DESC, id DESC`.
    pub assets: Vec<AssetRecord>,
    /// Cursor for the next page; `None` when this page is the last.
    pub next_before: Option<ListCursor>,
}

/// Query input for listing notification outbox rows in one factory.
#[derive(Debug, Clone)]
pub struct ListNotificationsQuery {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Optional exact dispatch-state filter.
    pub state: Option<String>,
    /// Optional ticket filter.
    pub ticket_id: Option<Uuid>,
    /// Page size, 1..=100 (validated by the HTTP layer).
    pub limit: u32,
    /// Exclusive keyset position; rows at or after the cursor are excluded.
    pub before: Option<ListCursor>,
}

/// Notification outbox row returned by the notifications list endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotificationOutboxRecord {
    /// Outbox row UUID string.
    pub outbox_id: String,
    /// Ledger event that enqueued this notification.
    pub event_id: String,
    /// Notification purpose (`ticket.new` or `ticket.reopened`).
    pub purpose: String,
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// Ticket UUID string.
    pub ticket_id: String,
    /// Resulting cycle number of the enqueueing event.
    pub cycle_no: i32,
    /// Configured recipient; `None` until recipient configuration exists.
    pub recipient: Option<String>,
    /// Dispatch state (`pending`, `claimed`, `sent`, `retry_scheduled`,
    /// `failed_permanent`, or `blocked`).
    pub state: String,
    /// Dispatch attempts recorded so far.
    pub attempt_count: i32,
    /// Next retry time when `retry_scheduled`, or the lease deadline while
    /// `claimed`; null otherwise.
    pub next_attempt_at: Option<String>,
    /// Sanitized last dispatch error, if any.
    pub last_error: Option<String>,
    /// RFC 3339 UTC enqueue time.
    pub created_at: String,
    /// RFC 3339 UTC last update time.
    pub updated_at: String,
}

/// One page of notification outbox rows plus the next keyset position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationListPage {
    /// Rows ordered by `created_at DESC, outbox_id DESC`.
    pub notifications: Vec<NotificationOutboxRecord>,
    /// Cursor for the next page; `None` when this page is the last.
    pub next_before: Option<ListCursor>,
}

/// Notification recipient creation input after HTTP validation.
#[derive(Debug, Clone)]
pub struct CreateNotificationRecipientCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Notification purpose (`ticket.new`, `ticket.reopened`, or `escalation`).
    pub purpose: String,
    /// Trimmed destination (E.164 phone number in production).
    pub destination: String,
    /// Trimmed display name; empty when not provided.
    pub display_name: String,
}

/// Notification recipient row returned by the recipients endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotificationRecipientRecord {
    /// Recipient row UUID string.
    pub recipient_id: String,
    /// Notification purpose (`ticket.new`, `ticket.reopened`, or `escalation`).
    pub purpose: String,
    /// Delivery channel (`whatsapp` in the pilot).
    pub channel: String,
    /// Delivery destination (E.164 phone number in production).
    pub destination: String,
    /// Human-readable label; empty when not provided.
    pub display_name: String,
    /// Whether recipient resolution includes this row.
    pub is_active: bool,
    /// RFC 3339 UTC creation time.
    pub created_at: String,
    /// RFC 3339 UTC last update time.
    pub updated_at: String,
}

/// Escalation settings upsert input after HTTP validation.
#[derive(Debug, Clone)]
pub struct UpsertEscalationSettingsCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Minutes an unacknowledged cycle may stay open (1..=10080).
    pub threshold_minutes: i32,
    /// Whether the single escalation rule is armed.
    pub enabled: bool,
}

/// Escalation settings row returned by the escalation-settings endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EscalationSettingsRecord {
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// Minutes an unacknowledged cycle may stay open.
    pub threshold_minutes: i32,
    /// Whether the single escalation rule is armed.
    pub enabled: bool,
    /// RFC 3339 UTC creation time.
    pub created_at: String,
    /// RFC 3339 UTC last update time.
    pub updated_at: String,
}

/// One local-time business-hour window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BusinessHourEntry {
    /// ISO weekday: 1 (Monday) .. 7 (Sunday).
    pub day_of_week: i16,
    /// Minutes from local midnight marking the window start (inclusive).
    pub start_minute: i16,
    /// Minutes from local midnight marking the window end (exclusive).
    pub end_minute: i16,
}

/// Business-hours replacement input after HTTP validation.
#[derive(Debug, Clone)]
pub struct ReplaceBusinessHoursCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Full replacement window set, ordered by ISO weekday.
    pub entries: Vec<BusinessHourEntry>,
}

/// Holiday creation input after HTTP validation.
#[derive(Debug, Clone)]
pub struct AddHolidayCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Factory-local holiday date.
    pub holiday_date: chrono::NaiveDate,
    /// Trimmed note; empty when not provided.
    pub note: String,
}

/// Holiday row returned by the holidays endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HolidayRecord {
    /// Factory-local holiday date (`YYYY-MM-DD`).
    pub holiday_date: String,
    /// Human-readable note; empty when not provided.
    pub note: String,
    /// RFC 3339 UTC creation time.
    pub created_at: String,
}

/// One notification row leased to a dispatcher by the claim endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClaimedNotificationRecord {
    /// Outbox row UUID string.
    pub outbox_id: String,
    /// Ledger event that enqueued this notification.
    pub event_id: String,
    /// Notification purpose (`ticket.new`, `ticket.reopened`, or `escalation`).
    pub purpose: String,
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// Ticket UUID string the notification is about.
    pub ticket_id: String,
    /// Asset UUID string of the ticket (joined from PostgreSQL) so the
    /// dispatcher can compose the message without extra reads.
    pub asset_id: String,
    /// Resulting cycle number of the enqueueing event.
    pub cycle_no: i32,
    /// Resolved delivery destination (never empty for claimed rows).
    pub recipient: String,
    /// Dispatch state; always `claimed` in this response.
    pub state: String,
    /// Dispatch attempts recorded so far, including this claim.
    pub attempt_count: i32,
    /// Lease deadline: the row returns to claimable state at this time if
    /// no outcome has been recorded.
    pub next_attempt_at: String,
    /// Sanitized last dispatch error, if any.
    pub last_error: Option<String>,
    /// RFC 3339 UTC enqueue time.
    pub created_at: String,
    /// RFC 3339 UTC claim time.
    pub updated_at: String,
}

/// Query input for the owner-summary ticket metrics read.
#[derive(Debug, Clone)]
pub struct ReportSummaryQuery {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Point-in-time used for the reporting window and age computations.
    pub as_of: chrono::DateTime<chrono::Utc>,
    /// Reporting lookback window in days (1..=3650, validated by the HTTP layer).
    pub lookback_days: u32,
}

/// Acknowledgement-time metrics for cycles opened inside the window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AcknowledgementStats {
    /// Acknowledged cycles opened in the window.
    pub count: i64,
    /// Median `acknowledged_at - opened_at` in seconds; null when count is 0.
    pub median_seconds: Option<f64>,
    /// Current cycles not yet acknowledged (`New`/`Reopened`), window-independent.
    pub unacknowledged_cycles: i64,
}

/// Resolution-time metrics for cycles opened inside the window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ResolutionStats {
    /// Resolved (or later) cycles opened in the window.
    pub count: i64,
    /// Median `resolved_at - opened_at` in seconds; null when count is 0.
    pub median_seconds: Option<f64>,
}

/// Current-status counts for open tickets (current cycle not `Verified`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenStatusCounts {
    /// Tickets currently in `New`.
    pub new: i64,
    /// Tickets currently in `Acknowledged`.
    pub acknowledged: i64,
    /// Tickets currently in `Resolved` (awaiting verification; still open).
    pub resolved: i64,
    /// Tickets currently in `Reopened` (awaiting fresh acknowledgement).
    pub reopened: i64,
}

/// Open-ticket age metrics for the current cycles of non-`Verified` tickets.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenTicketStats {
    /// Open tickets (current cycle not `Verified`).
    pub count: i64,
    /// Median `as_of - opened_at` in seconds; null when count is 0.
    pub median_age_seconds: Option<f64>,
    /// Oldest open age in seconds; null when count is 0.
    pub oldest_age_seconds: Option<i64>,
    /// Open tickets split by current status.
    pub by_status: OpenStatusCounts,
}

/// Repeat-breakdown metrics inside the window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RepeatBreakdownStats {
    /// Breakdown cycles opened after their asset's first cycle in the window.
    pub count: i64,
    /// Distinct tickets among those repeat cycles.
    pub affected_tickets: i64,
    /// Distinct assets with at least one repeat cycle.
    pub affected_assets: i64,
}

/// PM-overdue metrics at the summary point-in-time in the factory timezone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PmOverdueStats {
    /// Incomplete PM items due before today in the factory timezone.
    pub count: i64,
    /// Days overdue for the oldest incomplete item; null when count is 0.
    pub oldest_days_overdue: Option<i32>,
}

/// PM-completion metrics for items due inside the reporting window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PmCompletionStats {
    /// PM items due inside the reporting window.
    pub due_count: i64,
    /// Completed PM items due inside the reporting window.
    pub completed_count: i64,
    /// Completed items whose completion date was on or before the due date.
    pub on_time_completed_count: i64,
    /// `completed_count / due_count`; null when no items were due.
    pub completion_rate: Option<f64>,
    /// `on_time_completed_count / completed_count`; null when none completed.
    pub on_time_rate: Option<f64>,
}

/// Notification delivery failure and recovery counts inside the window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeliveryStats {
    /// Outbox rows that exhausted the retry budget (`failed_permanent`).
    pub failed_permanent: i64,
    /// Rows awaiting or scheduled for retry after at least one attempt.
    pub retrying: i64,
    /// Rows suppressed (`blocked`), for example escalation after acknowledgement.
    pub blocked: i64,
    /// Rows with no configured recipient (`unaddressed`, never claimable).
    pub unaddressed: i64,
    /// Rows eventually `sent` after more than one attempt.
    pub recovered: i64,
}

/// Escalation firing and escalation-delivery failure counts inside the window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EscalationStats {
    /// Escalation firings recorded inside the window.
    pub fired: i64,
    /// Escalation outbox rows in `failed_permanent` inside the window.
    pub failed_permanent: i64,
    /// Escalation outbox rows `sent` after more than one attempt inside the window.
    pub recovered: i64,
}

/// Owner-summary ticket metrics for one factory, computed in PostgreSQL.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReportSummaryRecord {
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// RFC 3339 UTC point-in-time used for the summary.
    pub as_of: String,
    /// Reporting lookback window in days.
    pub lookback_days: u32,
    /// RFC 3339 UTC window start (`as_of - lookback_days`).
    pub window_from: String,
    /// Acknowledgement-time metrics.
    pub acknowledgement_time_seconds: AcknowledgementStats,
    /// Resolution-time metrics.
    pub resolution_time_seconds: ResolutionStats,
    /// Open-ticket metrics.
    pub open_tickets: OpenTicketStats,
    /// Tickets whose current cycle is `Verified` (the `Closed` reporting label).
    pub closed_tickets: i64,
    /// Repeat-breakdown metrics.
    pub repeat_breakdowns: RepeatBreakdownStats,
    /// PM-overdue metrics at `as_of` in the factory timezone.
    pub pm_overdue: PmOverdueStats,
    /// PM-completion metrics for items due in the reporting window.
    pub pm_completion: PmCompletionStats,
    /// Delivery failure and recovery counts for outbox rows created in the window.
    pub delivery: DeliveryStats,
    /// Escalation firing and delivery failure counts in the window.
    pub escalations: EscalationStats,
}

/// Create-PM-item input after HTTP validation.
#[derive(Debug, Clone)]
pub struct CreatePmItemCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Asset the checklist item belongs to.
    pub asset_id: Uuid,
    /// Trimmed item description (1..=200 chars).
    pub description: String,
    /// Manually set due date.
    pub due_date: NaiveDate,
    /// Optional note (0..=500 chars after trimming).
    pub note: String,
}

/// Complete-PM-item input after HTTP validation.
#[derive(Debug, Clone)]
pub struct CompletePmItemCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// PM item to mark complete.
    pub pm_item_id: Uuid,
    /// Completion date entered by the supervisor/owner.
    pub completed_on: NaiveDate,
    /// Actor or person reference who completed the item.
    pub completed_by: String,
    /// Replacement note when supplied; existing note is kept when absent.
    pub note: Option<String>,
}

/// PM item returned by the PM-register endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PmItemRecord {
    /// PM item UUID string.
    pub id: String,
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// Asset UUID string.
    pub asset_id: String,
    /// Checklist item description.
    pub description: String,
    /// Due date as ISO date (YYYY-MM-DD).
    pub due_date: String,
    /// not_done or done.
    pub status: String,
    /// Completion date as ISO date, null until complete.
    pub completed_on: Option<String>,
    /// Completer reference, null until complete.
    pub completed_by: Option<String>,
    /// Optional note.
    pub note: String,
    /// RFC 3339 UTC creation time.
    pub created_at: String,
    /// RFC 3339 UTC last update time.
    pub updated_at: String,
}

/// Query input for the PM-item list endpoint.
#[derive(Debug, Clone)]
pub struct ListPmItemsQuery {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Filter: not_done, done, or overdue (not done and due before today in
    /// the factory timezone).
    pub status: Option<String>,
    /// Optional asset UUID filter.
    pub asset_id: Option<Uuid>,
    /// Page size (1..=100).
    pub limit: u32,
    /// Optional keyset cursor (created_at, id).
    pub before: Option<ListCursor>,
}

/// PM-item list page.
#[derive(Debug, Clone)]
pub struct PmItemListPage {
    /// PM items in the page.
    pub items: Vec<PmItemRecord>,
    /// Cursor for the next page, if any.
    pub next_before: Option<ListCursor>,
}

/// Upsert owner-summary schedule input after HTTP validation.
#[derive(Debug, Clone)]
pub struct UpsertOwnerSummaryScheduleCommand {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Days between assembled summary deliveries (1..=90).
    pub cadence_days: i32,
    /// Lookback window in days used for each delivery (1..=3650).
    pub lookback_days: i32,
    /// Whether the cadence worker generates deliveries for this factory.
    pub enabled: bool,
}

/// Owner-summary cadence schedule for one factory.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnerSummaryScheduleRecord {
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// Days between deliveries.
    pub cadence_days: i32,
    /// Lookback window in days.
    pub lookback_days: i32,
    /// Whether the cadence is active.
    pub enabled: bool,
    /// RFC 3339 UTC time of the last generated delivery, null before the first.
    pub last_generated_at: Option<String>,
    /// RFC 3339 UTC creation time.
    pub created_at: String,
    /// RFC 3339 UTC last update time.
    pub updated_at: String,
}

/// Persisted owner-summary delivery snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OwnerSummaryDeliveryRecord {
    /// Delivery UUID string.
    pub delivery_id: String,
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// RFC 3339 UTC generation time.
    pub generated_at: String,
    /// RFC 3339 UTC point-in-time inside the assembled summary.
    pub as_of: String,
    /// RFC 3339 UTC window start inside the assembled summary.
    pub window_from: String,
    /// Lookback window in days.
    pub lookback_days: u32,
    /// Full assembled owner-summary record.
    pub summary: ReportSummaryRecord,
}

/// Query input for the owner-summary delivery list endpoint.
#[derive(Debug, Clone)]
pub struct ListOwnerSummaryDeliveriesQuery {
    /// Tenant scope.
    pub tenant_id: Uuid,
    /// Factory scope.
    pub factory_id: Uuid,
    /// Page size (1..=100).
    pub limit: u32,
    /// Optional keyset cursor (generated_at, delivery_id).
    pub before: Option<ListCursor>,
}

/// Owner-summary delivery list page.
#[derive(Debug, Clone)]
pub struct OwnerSummaryDeliveryListPage {
    /// Deliveries in the page.
    pub deliveries: Vec<OwnerSummaryDeliveryRecord>,
    /// Cursor for the next page, if any.
    pub next_before: Option<ListCursor>,
}

/// PostgreSQL transactional outbox payload projected to MongoDB.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OutboxEvent {
    /// Durable event identifier.
    pub event_id: String,
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// Ticket UUID string.
    pub ticket_id: String,
    /// Resulting cycle number.
    pub cycle_no: i32,
    /// Canonical event type.
    pub event_type: String,
    /// Actor identifier.
    pub actor_id: String,
    /// Actor role.
    pub actor_role: String,
    /// RFC 3339 UTC event time.
    pub occurred_at: String,
    /// RFC 3339 UTC ledger received time.
    pub recorded_at: String,
    /// Normalized reason for cycle-ending events, otherwise `None`.
    pub reason: Option<String>,
    /// Optional ODK/source submission reference.
    pub source_submission_id: Option<String>,
    /// Optional source form version reference.
    pub source_form_version: Option<String>,
    /// Event schema version (1).
    pub schema_version: i32,
}

/// Projected timeline event served from MongoDB.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimelineEvent {
    /// Durable event identifier (MongoDB `_id`).
    pub event_id: String,
    /// Tenant UUID string.
    pub tenant_id: String,
    /// Factory UUID string.
    pub factory_id: String,
    /// Ticket UUID string.
    pub ticket_id: String,
    /// Resulting cycle number.
    pub cycle_no: i32,
    /// Canonical event type.
    pub event_type: String,
    /// Actor identifier.
    pub actor_id: String,
    /// Actor role.
    pub actor_role: String,
    /// RFC 3339 UTC event time from BSON DateTime.
    pub occurred_at: String,
    /// RFC 3339 UTC recorded time from BSON DateTime.
    pub recorded_at: String,
    /// Normalized reason, if any.
    pub reason: Option<String>,
    /// Optional source submission reference.
    pub source_submission_id: Option<String>,
    /// Optional source form version reference.
    pub source_form_version: Option<String>,
    /// Event schema version (1).
    pub schema_version: i32,
    /// Always true: this is a derived projection, never canonical.
    pub derived: bool,
}

/// Timeline read-model response.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimelineResponse {
    /// Ticket UUID string.
    pub ticket_id: String,
    /// Always true: the timeline is derived from the ledger/outbox.
    pub derived: bool,
    /// Applied events in occurred-at ascending order.
    pub events: Vec<TimelineEvent>,
}
