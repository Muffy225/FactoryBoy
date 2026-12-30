//! PostgreSQL-backed commands, queries, ledger idempotency, and Redis cache.
//!
//! PostgreSQL is the sole authority for canonical state and the append-only
//! event ledger. Redis is an ephemeral fail-open acceleration/counter layer;
//! MongoDB is a derived projection read model.

use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use factoryboy_core::{
    evaluate_creation, evaluate_transition, validate_event_time, DigestInput, EngineRequest,
    EventType, OperationKind, RejectionKind, TicketStatus, TransitionEvaluation,
};
use serde_json::{json, Value};
use sqlx::types::Json;
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use crate::db;
use crate::error::{
    is_unique_violation, map_sqlx_error, unique_violation_constraint, ApiError,
};
use crate::models::{
    AcknowledgementStats, AddHolidayCommand, AssetListPage, AssetRecord, BusinessHourEntry,
    ClaimedNotificationRecord, CommandResponse, CompletePmItemCommand, CreateAssetCommand,
    CreateFactoryCommand, CreateNotificationRecipientCommand, CreatePmItemCommand,
    CreateTenantCommand, CreateTicketCommand, CycleSnapshot, DeliveryStats,
    EscalationSettingsRecord, EscalationStats, FactoryListPage, FactoryRecord, HolidayRecord,
    ListAssetsQuery, ListCursor, ListFactoriesQuery, ListNotificationsQuery,
    ListOwnerSummaryDeliveriesQuery, ListPmItemsQuery, ListTenantsQuery, ListTicketsQuery,
    NotificationListPage, NotificationOutboxRecord, NotificationRecipientRecord,
    OpenStatusCounts, OpenTicketStats, OutboxEvent, OwnerSummaryDeliveryListPage,
    OwnerSummaryDeliveryRecord, OwnerSummaryScheduleRecord, PmCompletionStats, PmItemListPage,
    PmItemRecord, PmOverdueStats, RepeatBreakdownStats, ReplaceBusinessHoursCommand,
    ReportSummaryQuery, ReportSummaryRecord, ResolutionStats, TenantListPage, TenantRecord,
    TicketListPage, TicketSnapshot, TicketSummary, TimelineResponse, TransitionCommand,
    UpsertEscalationSettingsCommand, UpsertOwnerSummaryScheduleCommand,
};
use crate::mongo_store::MongoStore;
use crate::redis_store::RedisStore;
use crate::timefmt::format_ts;

/// Live readiness of the external dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentHealth {
    /// PostgreSQL reachable.
    pub postgres: bool,
    /// Redis reachable.
    pub redis: bool,
    /// MongoDB reachable.
    pub mongo: bool,
}

/// Shared engine persistence and adapter bundle.
#[derive(Clone)]
pub struct EngineStore {
    pg: PgPool,
    redis: RedisStore,
    mongo: MongoStore,
}

#[derive(Debug, Clone, FromRow)]
struct TenantRow {
    id: Uuid,
    name: String,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct FactoryRow {
    id: Uuid,
    tenant_id: Uuid,
    name: String,
    timezone: String,
    language: String,
    currency: String,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct AssetRow {
    id: Uuid,
    tenant_id: Uuid,
    factory_id: Uuid,
    name: String,
    description: Option<String>,
    line: String,
    location: String,
    criticality: String,
    qr_code: String,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct TicketRow {
    id: Uuid,
    tenant_id: Uuid,
    factory_id: Uuid,
    asset_id: Uuid,
    status: String,
    cycle_no: i32,
    version: i32,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct CycleRow {
    cycle_no: i32,
    opened_at: DateTime<Utc>,
    acknowledged_at: Option<DateTime<Utc>>,
    resolved_at: Option<DateTime<Utc>>,
    verified_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
    ended_reason: Option<String>,
}

/// Recorded timestamps of the current cycle, used to order `occurred_at`.
#[derive(Debug, Clone, FromRow)]
struct CycleTimesRow {
    opened_at: DateTime<Utc>,
    acknowledged_at: Option<DateTime<Utc>>,
    resolved_at: Option<DateTime<Utc>>,
    verified_at: Option<DateTime<Utc>>,
}

impl CycleTimesRow {
    /// Latest timestamp already recorded for the cycle (always at least `opened_at`).
    fn latest(&self) -> DateTime<Utc> {
        [
            Some(self.opened_at),
            self.acknowledged_at,
            self.resolved_at,
            self.verified_at,
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(self.opened_at)
    }
}

#[derive(Debug, Clone, FromRow)]
struct LedgerRow {
    payload_digest: String,
    outcome: String,
    error_code: Option<String>,
    result: Json<Value>,
}

#[derive(Debug, Clone, FromRow)]
struct NotificationOutboxRow {
    outbox_id: Uuid,
    event_id: String,
    purpose: String,
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
    cycle_no: i32,
    recipient: String,
    state: String,
    attempt_count: i32,
    next_attempt_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct NotificationRecipientRow {
    recipient_id: Uuid,
    purpose: String,
    channel: String,
    destination: String,
    display_name: String,
    is_active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct EscalationSettingsRow {
    tenant_id: Uuid,
    factory_id: Uuid,
    threshold_minutes: i32,
    enabled: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct BusinessHourRow {
    day_of_week: i16,
    start_minute: i16,
    end_minute: i16,
}

#[derive(Debug, Clone, FromRow)]
struct HolidayRow {
    holiday_date: chrono::NaiveDate,
    note: String,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct PmItemRow {
    id: Uuid,
    tenant_id: Uuid,
    factory_id: Uuid,
    asset_id: Uuid,
    description: String,
    due_date: NaiveDate,
    status: String,
    completed_on: Option<NaiveDate>,
    completed_by: Option<String>,
    note: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct OwnerSummaryScheduleRow {
    tenant_id: Uuid,
    factory_id: Uuid,
    cadence_days: i32,
    lookback_days: i32,
    enabled: bool,
    last_generated_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct OwnerSummaryDeliveryRow {
    delivery_id: Uuid,
    tenant_id: Uuid,
    factory_id: Uuid,
    generated_at: DateTime<Utc>,
    as_of: DateTime<Utc>,
    window_from: DateTime<Utc>,
    lookback_days: i32,
    summary: Json<Value>,
}

/// Claim query output: outbox columns plus the ticket's asset joined in.
#[derive(Debug, Clone, FromRow)]
struct ClaimedNotificationRow {
    outbox_id: Uuid,
    event_id: String,
    purpose: String,
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
    asset_id: Uuid,
    cycle_no: i32,
    recipient: String,
    state: String,
    attempt_count: i32,
    next_attempt_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

/// Scalar aggregate outputs of the owner-summary query. Medians are null when
/// their population is empty; everything else is a plain count.
#[derive(Debug, Clone, FromRow)]
struct SummaryRow {
    ack_count: i64,
    ack_median: Option<f64>,
    res_count: i64,
    res_median: Option<f64>,
    open_count: i64,
    open_median: Option<f64>,
    open_oldest: Option<i64>,
    n_new: i64,
    n_acknowledged: i64,
    n_resolved: i64,
    n_reopened: i64,
    n_verified: i64,
    unacknowledged: i64,
    repeat_count: i64,
    repeat_tickets: i64,
    repeat_assets: i64,
    pm_overdue_count: i64,
    pm_oldest_overdue: Option<i32>,
    pm_due_count: i64,
    pm_completed_count: i64,
    pm_on_time_count: i64,
    delivery_failed_permanent: i64,
    delivery_retrying: i64,
    delivery_blocked: i64,
    delivery_unaddressed: i64,
    delivery_recovered: i64,
    escalations_fired: i64,
    escalation_failed_permanent: i64,
    escalation_recovered: i64,
}

/// Unique partial index that keeps one creation event per source submission.
const CREATION_SOURCE_UNIQUE_INDEX: &str = "event_ledger_creation_source_uidx";

/// Maximum dispatch attempts before a retryable failure becomes
/// `failed_permanent` (pilot policy; documented in architecture.md).
pub const MAX_DISPATCH_ATTEMPTS: i32 = 5;

/// Fixed backoff applied before a retryable row becomes claimable again
/// (pilot policy; documented in architecture.md).
pub const RETRY_BACKOFF_SECONDS: i64 = 60;

impl EngineStore {
    /// Bundles connected PostgreSQL and Redis/Mongo adapters.
    pub fn new(pg: PgPool, redis: RedisStore, mongo: MongoStore) -> Self {
        Self { pg, redis, mongo }
    }

    /// Readiness probe for all three dependencies; each has its own 1s timeout.
    pub async fn probe_components(&self) -> ComponentHealth {
        let (postgres, redis, mongo) = tokio::join!(
            db::ping(&self.pg),
            self.redis.ping(),
            self.mongo.ping()
        );
        ComponentHealth {
            postgres,
            redis,
            mongo,
        }
    }

    /// Returns true if Redis is reachable (used by readiness only).
    pub async fn check_redis(&self) -> bool {
        self.redis.ping().await
    }

    /// Applies the fixed-window rate limit for `scope`.
    pub async fn check_rate_limit(&self, scope: &str) -> crate::redis_store::RateLimitDecision {
        self.redis.check_rate_limit(scope, Utc::now()).await
    }

    /// Exposes the PostgreSQL pool for the background projection worker.
    pub fn pg_pool(&self) -> PgPool {
        self.pg.clone()
    }

    /// Exposes the MongoDB adapter for the background projection worker.
    pub fn mongo_store(&self) -> MongoStore {
        self.mongo.clone()
    }

    /// Creates a tenant and returns its API representation.
    pub async fn create_tenant(&self, cmd: CreateTenantCommand) -> Result<TenantRecord, ApiError> {
        let id = Uuid::new_v4();
        let created_at = Utc::now();
        let row = sqlx::query_as::<_, TenantRow>(
            "INSERT INTO tenants (id, name, created_at) VALUES ($1, $2, $3) \
             RETURNING id, name, created_at",
        )
        .bind(id)
        .bind(&cmd.name)
        .bind(created_at)
        .fetch_one(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("create tenant", err))?;
        Ok(tenant_record(row))
    }

    /// Creates a factory under an existing tenant.
    pub async fn create_factory(
        &self,
        cmd: CreateFactoryCommand,
    ) -> Result<FactoryRecord, ApiError> {
        let tenant_exists = sqlx::query_scalar::<_, i32>("SELECT 1 FROM tenants WHERE id = $1")
            .bind(cmd.tenant_id)
            .fetch_optional(&self.pg)
            .await
            .map_err(|err| map_sqlx_error("check tenant existence", err))?;
        if tenant_exists.is_none() {
            return Err(ApiError::not_found("tenant not found"));
        }

        let id = Uuid::new_v4();
        let created_at = Utc::now();
        let row = sqlx::query_as::<_, FactoryRow>(
            "INSERT INTO factories (id, tenant_id, name, timezone, language, currency, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             RETURNING id, tenant_id, name, timezone, language, currency, created_at",
        )
        .bind(id)
        .bind(cmd.tenant_id)
        .bind(&cmd.name)
        .bind(&cmd.timezone)
        .bind(&cmd.language)
        .bind(&cmd.currency)
        .bind(created_at)
        .fetch_one(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("create factory", err))?;
        Ok(factory_record(row))
    }

    /// Creates an asset with a one-to-one QR mapping within its factory.
    pub async fn create_asset(&self, cmd: CreateAssetCommand) -> Result<AssetRecord, ApiError> {
        let factory_exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM factories WHERE tenant_id = $1 AND id = $2",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("check factory existence", err))?;
        if factory_exists.is_none() {
            return Err(ApiError::not_found("factory not found"));
        }

        let id = Uuid::new_v4();
        let created_at = Utc::now();
        let insert = sqlx::query_as::<_, AssetRow>(
            "INSERT INTO assets \
             (id, tenant_id, factory_id, name, description, line, location, criticality, qr_code, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
             RETURNING id, tenant_id, factory_id, name, description, line, location, criticality, qr_code, created_at",
        )
        .bind(id)
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(&cmd.name)
        .bind(&cmd.description)
        .bind(&cmd.line)
        .bind(&cmd.location)
        .bind(&cmd.criticality)
        .bind(&cmd.qr_code)
        .bind(created_at)
        .fetch_one(&self.pg)
        .await;

        let row = match insert {
            Ok(row) => row,
            Err(err) if is_unique_violation(&err) => {
                return Err(ApiError::qr_code_conflict(&cmd.qr_code));
            }
            Err(err) => return Err(map_sqlx_error("create asset", err)),
        };
        Ok(asset_record(row))
    }

    /// Creates a ticket in `New`, cycle 1, idempotently by `event_id`.
    pub async fn create_ticket(
        &self,
        cmd: CreateTicketCommand,
    ) -> Result<CommandResponse, ApiError> {
        let digest = creation_digest(&cmd);
        let received_at = Utc::now();
        if let Some(cached) = self
            .redis
            .get_event_result(&cmd.event_id, &digest)
            .await
        {
            return Ok(CommandResponse {
                http_status: 200,
                body: cached.body,
                replayed: true,
            });
        }

        let mut tx = self
            .pg
            .begin()
            .await
            .map_err(|err| map_sqlx_error("begin create ticket transaction", err))?;

        // Existing events replay or conflict by event_id + digest before any
        // asset lookup: the outcome was recorded against the asset in the
        // original request, so a retry must be evaluated from the ledger.
        if let Some(ledger) = fetch_ledger(&mut *tx, &cmd.event_id)
            .await
            .map_err(|err| map_sqlx_error("read event ledger", err))?
        {
            let _ = tx.rollback().await;
            return ledger_replay(&cmd.event_id, ledger, &digest);
        }

        // Offline capture may be arbitrarily old, but it may not be dated
        // beyond the allowed future clock skew.
        if let Err(err) = validate_event_time(cmd.occurred_at, received_at, None) {
            let _ = tx.rollback().await;
            return Err(ApiError::invalid_request(err.message()));
        }

        // New events must reference an asset in the path's tenant/factory scope.
        let asset_exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM assets WHERE tenant_id = $1 AND factory_id = $2 AND id = $3",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.asset_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| map_sqlx_error("check asset scope", err))?;
        if asset_exists.is_none() {
            return Err(ApiError::not_found("asset not found"));
        }

        match evaluate_creation(cmd.actor_role) {
            TransitionEvaluation::Allowed {
                next_status,
                next_cycle_no,
                ..
            } => {
                let ticket_id = Uuid::new_v4();
                let cycle_no = i32::try_from(next_cycle_no).map_err(|_| {
                    map_sqlx_error(
                        "creation cycle conversion",
                        sqlx::Error::Protocol("cycle number overflow".to_string()),
                    )
                })?;
                sqlx::query(
                    "INSERT INTO tickets \
                     (id, tenant_id, factory_id, asset_id, status, cycle_no, version, created_at, updated_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, 1, $7, $7)",
                )
                .bind(ticket_id)
                .bind(cmd.tenant_id)
                .bind(cmd.factory_id)
                .bind(cmd.asset_id)
                .bind(next_status.as_str())
                .bind(cycle_no)
                .bind(cmd.occurred_at)
                .execute(&mut *tx)
                .await
                .map_err(|err| map_sqlx_error("insert ticket", err))?;

                sqlx::query(
                    "INSERT INTO ticket_cycles \
                     (ticket_id, cycle_no, tenant_id, factory_id, opened_at) \
                     VALUES ($1, $2, $3, $4, $5)",
                )
                .bind(ticket_id)
                .bind(cycle_no)
                .bind(cmd.tenant_id)
                .bind(cmd.factory_id)
                .bind(cmd.occurred_at)
                .execute(&mut *tx)
                .await
                .map_err(|err| map_sqlx_error("insert ticket cycle", err))?;

                let snapshot = load_snapshot_by_id(
                    &mut *tx,
                    cmd.tenant_id,
                    cmd.factory_id,
                    ticket_id,
                )
                .await
                .map_err(|err| map_sqlx_error("load created ticket snapshot", err))?
                .ok_or_else(ApiError::internal_error)?;
                let result_body = applied_body(&cmd.event_id, &snapshot);

                let ledger_insert = insert_applied_ledger(
                    &mut *tx,
                    &cmd.event_id,
                    cmd.tenant_id,
                    cmd.factory_id,
                    ticket_id,
                    cycle_no,
                    "ticket.created",
                    &cmd.actor_id,
                    cmd.actor_role.as_str(),
                    cmd.occurred_at,
                    received_at,
                    cmd.source_submission_id.as_deref(),
                    cmd.source_form_version.as_deref(),
                    None,
                    &digest,
                    &result_body,
                )
                .await;
                if let Err(err) = ledger_insert {
                    if is_unique_violation(&err) {
                        let constraint =
                            unique_violation_constraint(&err).map(str::to_string);
                        let _ = tx.rollback().await;
                        return self
                            .resolve_creation_ledger_conflict(
                                &cmd.event_id,
                                &digest,
                                constraint.as_deref(),
                                cmd.source_submission_id.as_deref(),
                            )
                            .await;
                    }
                    return Err(map_sqlx_error("insert applied ledger", err));
                }

                let outbox = OutboxEvent {
                    event_id: cmd.event_id.clone(),
                    tenant_id: cmd.tenant_id.to_string(),
                    factory_id: cmd.factory_id.to_string(),
                    ticket_id: ticket_id.to_string(),
                    cycle_no,
                    event_type: "ticket.created".to_string(),
                    actor_id: cmd.actor_id.clone(),
                    actor_role: cmd.actor_role.as_str().to_string(),
                    occurred_at: format_ts(cmd.occurred_at),
                    recorded_at: format_ts(received_at),
                    reason: None,
                    source_submission_id: cmd.source_submission_id.clone(),
                    source_form_version: cmd.source_form_version.clone(),
                    schema_version: 1,
                };
                insert_outbox(&mut *tx, &outbox, received_at)
                    .await
                    .map_err(|err| map_sqlx_error("insert projection outbox", err))?;

                enqueue_notifications(
                    &mut *tx,
                    &cmd.event_id,
                    "ticket.new",
                    cmd.tenant_id,
                    cmd.factory_id,
                    ticket_id,
                    cycle_no,
                    received_at,
                )
                .await
                .map_err(|err| map_sqlx_error("insert ticket.new notification", err))?;

                tx.commit()
                    .await
                    .map_err(|err| map_sqlx_error("commit create ticket", err))?;

                self.redis
                    .set_event_result(&cmd.event_id, &digest, result_body.clone())
                    .await;

                Ok(CommandResponse {
                    http_status: 201,
                    body: result_body,
                    replayed: false,
                })
            }
            TransitionEvaluation::Rejected(rejection) => {
                if rejection.kind == RejectionKind::RoleNotAllowed {
                    let details = json!({
                        "event_id": cmd.event_id,
                        "event_type": "ticket.created",
                        "actor_role": cmd.actor_role.as_str()
                    });
                    Err(ApiError::new(
                        403,
                        "role_not_allowed",
                        "actor_role is not allowed to create tickets",
                        details,
                    ))
                } else {
                    Err(ApiError::invalid_request(
                        "actor_role cannot create a ticket",
                    ))
                }
            }
        }
    }

    /// Applies a lifecycle transition or records an idempotent rejection.
    pub async fn transition_ticket(
        &self,
        cmd: TransitionCommand,
    ) -> Result<CommandResponse, ApiError> {
        let digest = transition_digest(&cmd);
        let received_at = Utc::now();
        if let Some(cached) = self
            .redis
            .get_event_result(&cmd.event_id, &digest)
            .await
        {
            return Ok(CommandResponse {
                http_status: 200,
                body: cached.body,
                replayed: true,
            });
        }

        let mut tx = self
            .pg
            .begin()
            .await
            .map_err(|err| map_sqlx_error("begin transition transaction", err))?;

        let ticket = sqlx::query_as::<_, TicketRow>(
            "SELECT id, tenant_id, factory_id, asset_id, status, cycle_no, version, created_at, updated_at \
             FROM tickets \
             WHERE tenant_id = $1 AND factory_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.ticket_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| map_sqlx_error("lock ticket", err))?;
        let Some(ticket) = ticket else {
            return Err(ApiError::not_found("ticket not found"));
        };

        if let Some(ledger) = fetch_ledger(&mut *tx, &cmd.event_id)
            .await
            .map_err(|err| map_sqlx_error("read event ledger", err))?
        {
            return ledger_replay(&cmd.event_id, ledger, &digest);
        }

        let current_status =
            parse_status(&ticket.status).ok_or_else(ApiError::internal_error)?;
        let current_cycle_no =
            u32::try_from(ticket.cycle_no).map_err(|_| ApiError::internal_error())?;
        let request = EngineRequest {
            current_status,
            current_cycle_no,
            expected_status: cmd.expected_status,
            expected_cycle_no: cmd.expected_cycle_no,
            event_type: cmd.event_type,
            actor_role: cmd.actor_role,
            reopen_reason: cmd.reason,
        };

        let evaluation = evaluate_transition(&request);
        match evaluation {
            TransitionEvaluation::Rejected(rejection) => {
                if rejection.kind == RejectionKind::InvalidInput {
                    return Err(ApiError::invalid_request("invalid transition input"));
                }
                let (status, code, message) = match rejection.kind {
                    RejectionKind::StaleState => (
                        409,
                        "stale_ticket_state",
                        "ticket state does not match expected_status/expected_cycle_no",
                    ),
                    RejectionKind::InvalidTransition => (
                        422,
                        "invalid_transition",
                        "event is not allowed from the current ticket state",
                    ),
                    RejectionKind::RoleNotAllowed => (
                        403,
                        "role_not_allowed",
                        "actor_role is not allowed to perform this event",
                    ),
                    RejectionKind::InvalidInput => unreachable!("handled above"),
                };
                let details = rejection_details(
                    &cmd,
                    current_status,
                    current_cycle_no,
                );
                let body = ApiError::new(status, code, message, details).to_json();
                let ledger_insert = insert_rejected_ledger(
                    &mut *tx,
                    &cmd,
                    ticket.cycle_no,
                    code,
                    &digest,
                    &body,
                    received_at,
                )
                .await;
                if let Err(err) = ledger_insert {
                    if is_unique_violation(&err) {
                        let _ = tx.rollback().await;
                        return self.replay_from_pool(&cmd.event_id, &digest).await;
                    }
                    return Err(map_sqlx_error("insert rejected ledger", err));
                }
                tx.commit()
                    .await
                    .map_err(|err| map_sqlx_error("commit rejected transition", err))?;
                Ok(CommandResponse {
                    http_status: status,
                    body,
                    replayed: false,
                })
            }
            TransitionEvaluation::Allowed {
                next_status,
                next_cycle_no,
                normalized_reason,
                ..
            } => {
                // A new lifecycle event may not be dated before the latest
                // timestamp already recorded for the current cycle, nor beyond
                // future clock skew. State rejections still take precedence and
                // are recorded as before; a rejected time is not ledgered.
                let cycle_times = sqlx::query_as::<_, CycleTimesRow>(
                    "SELECT opened_at, acknowledged_at, resolved_at, verified_at \
                     FROM ticket_cycles WHERE ticket_id = $1 AND cycle_no = $2",
                )
                .bind(ticket.id)
                .bind(ticket.cycle_no)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|err| map_sqlx_error("load current cycle times", err))?
                .ok_or_else(ApiError::internal_error)?;
                if let Err(err) = validate_event_time(
                    cmd.occurred_at,
                    received_at,
                    Some(cycle_times.latest()),
                ) {
                    let _ = tx.rollback().await;
                    return Err(ApiError::invalid_request(err.message()));
                }

                let next_cycle_i32 =
                    i32::try_from(next_cycle_no).map_err(|_| ApiError::internal_error())?;
                let cycle_reason = match cmd.event_type {
                    EventType::StillDown | EventType::Reopened => {
                        let Some(reason) = normalized_reason else {
                            tracing::error!("engine allowed cycle-ending event without reason");
                            return Err(ApiError::internal_error());
                        };
                        Some(reason)
                    }
                    _ => None,
                };
                let reason_str = cycle_reason.map(|reason| reason.as_str());

                sqlx::query(
                    "UPDATE tickets \
                     SET status = $1, cycle_no = $2, version = version + 1, updated_at = $3 \
                     WHERE id = $4 AND tenant_id = $5 AND factory_id = $6",
                )
                .bind(next_status.as_str())
                .bind(next_cycle_i32)
                .bind(cmd.occurred_at)
                .bind(ticket.id)
                .bind(cmd.tenant_id)
                .bind(cmd.factory_id)
                .execute(&mut *tx)
                .await
                .map_err(|err| map_sqlx_error("update ticket", err))?;

                let current_cycle = ticket.cycle_no;
                match cmd.event_type {
                    EventType::Acknowledged => {
                        update_cycle_field(
                            &mut *tx,
                            ticket.id,
                            current_cycle,
                            "acknowledged_at",
                            cmd.occurred_at,
                        )
                        .await?;
                        // Acknowledging the cycle suppresses any escalation
                        // that was queued but not yet claimed; a claimed lease
                        // is already in flight and is left to its dispatcher.
                        sqlx::query(
                            "UPDATE notification_outbox \
                             SET state = 'blocked', updated_at = $4 \
                             WHERE ticket_id = $1 AND cycle_no = $2 \
                               AND purpose = 'escalation' \
                               AND state IN ('pending', 'retry_scheduled')",
                        )
                        .bind(ticket.id)
                        .bind(current_cycle)
                        .bind(cmd.occurred_at)
                        .bind(received_at)
                        .execute(&mut *tx)
                        .await
                        .map_err(|err| map_sqlx_error("suppress pending escalations", err))?;
                    }
                    EventType::Resolved => {
                        update_cycle_field(
                            &mut *tx,
                            ticket.id,
                            current_cycle,
                            "resolved_at",
                            cmd.occurred_at,
                        )
                        .await?;
                    }
                    EventType::Verified => {
                        update_cycle_field(
                            &mut *tx,
                            ticket.id,
                            current_cycle,
                            "verified_at",
                            cmd.occurred_at,
                        )
                        .await?;
                    }
                    EventType::StillDown | EventType::Reopened => {
                        let result = sqlx::query(
                            "UPDATE ticket_cycles SET ended_at = $1, ended_reason = $2 \
                             WHERE ticket_id = $3 AND cycle_no = $4",
                        )
                        .bind(cmd.occurred_at)
                        .bind(reason_str)
                        .bind(ticket.id)
                        .bind(current_cycle)
                        .execute(&mut *tx)
                        .await
                        .map_err(|err| map_sqlx_error("end ticket cycle", err))?;
                        if result.rows_affected() != 1 {
                            tracing::error!("current ticket cycle row missing during transition");
                            return Err(ApiError::internal_error());
                        }
                        sqlx::query(
                            "INSERT INTO ticket_cycles \
                             (ticket_id, cycle_no, tenant_id, factory_id, opened_at) \
                             VALUES ($1, $2, $3, $4, $5)",
                        )
                        .bind(ticket.id)
                        .bind(next_cycle_i32)
                        .bind(cmd.tenant_id)
                        .bind(cmd.factory_id)
                        .bind(cmd.occurred_at)
                        .execute(&mut *tx)
                        .await
                        .map_err(|err| map_sqlx_error("open next ticket cycle", err))?;
                    }
                    EventType::Created => {
                        tracing::error!("ticket.created cannot be applied as a transition");
                        return Err(ApiError::internal_error());
                    }
                }

                let snapshot = load_snapshot_by_id(
                    &mut *tx,
                    cmd.tenant_id,
                    cmd.factory_id,
                    ticket.id,
                )
                .await
                .map_err(|err| map_sqlx_error("load transitioned ticket snapshot", err))?
                .ok_or_else(ApiError::internal_error)?;
                let result_body = applied_body(&cmd.event_id, &snapshot);

                let ledger_insert = insert_applied_ledger(
                    &mut *tx,
                    &cmd.event_id,
                    cmd.tenant_id,
                    cmd.factory_id,
                    ticket.id,
                    next_cycle_i32,
                    cmd.event_type.as_str(),
                    &cmd.actor_id,
                    cmd.actor_role.as_str(),
                    cmd.occurred_at,
                    received_at,
                    cmd.source_submission_id.as_deref(),
                    cmd.source_form_version.as_deref(),
                    reason_str,
                    &digest,
                    &result_body,
                )
                .await;
                if let Err(err) = ledger_insert {
                    if is_unique_violation(&err) {
                        let _ = tx.rollback().await;
                        return self.replay_from_pool(&cmd.event_id, &digest).await;
                    }
                    return Err(map_sqlx_error("insert applied transition ledger", err));
                }

                let outbox = OutboxEvent {
                    event_id: cmd.event_id.clone(),
                    tenant_id: cmd.tenant_id.to_string(),
                    factory_id: cmd.factory_id.to_string(),
                    ticket_id: ticket.id.to_string(),
                    cycle_no: next_cycle_i32,
                    event_type: cmd.event_type.as_str().to_string(),
                    actor_id: cmd.actor_id.clone(),
                    actor_role: cmd.actor_role.as_str().to_string(),
                    occurred_at: format_ts(cmd.occurred_at),
                    recorded_at: format_ts(received_at),
                    reason: reason_str.map(str::to_string),
                    source_submission_id: cmd.source_submission_id.clone(),
                    source_form_version: cmd.source_form_version.clone(),
                    schema_version: 1,
                };
                insert_outbox(&mut *tx, &outbox, received_at)
                    .await
                    .map_err(|err| map_sqlx_error("insert transition outbox", err))?;

                // A cycle-ending event puts the ticket back into `Reopened`,
                // which re-arms the new/reopened notification for the new cycle.
                if matches!(cmd.event_type, EventType::StillDown | EventType::Reopened) {
                    enqueue_notifications(
                        &mut *tx,
                        &cmd.event_id,
                        "ticket.reopened",
                        cmd.tenant_id,
                        cmd.factory_id,
                        ticket.id,
                        next_cycle_i32,
                        received_at,
                    )
                    .await
                    .map_err(|err| map_sqlx_error("insert ticket.reopened notification", err))?;
                }

                tx.commit()
                    .await
                    .map_err(|err| map_sqlx_error("commit allowed transition", err))?;

                self.redis
                    .set_event_result(&cmd.event_id, &digest, result_body.clone())
                    .await;

                Ok(CommandResponse {
                    http_status: 200,
                    body: result_body,
                    replayed: false,
                })
            }
        }
    }

    /// Reads the canonical ticket state and cycle history from PostgreSQL.
    pub async fn get_ticket(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<TicketSnapshot, ApiError> {
        let mut conn = self
            .pg
            .acquire()
            .await
            .map_err(|err| map_sqlx_error("acquire connection for get ticket", err))?;
        load_snapshot(&mut conn, tenant_id, factory_id, ticket_id)
            .await
            .map_err(|err| map_sqlx_error("get ticket", err))?
            .ok_or_else(|| ApiError::not_found("ticket not found"))
    }

    /// Reads the derived timeline from MongoDB after confirming the ticket
    /// exists in PostgreSQL.
    pub async fn get_timeline(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<TimelineResponse, ApiError> {
        let exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM tickets WHERE tenant_id = $1 AND factory_id = $2 AND id = $3",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .bind(ticket_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("check ticket before timeline", err))?;
        if exists.is_none() {
            return Err(ApiError::not_found("ticket not found"));
        }

        let events = match tokio::time::timeout(
            Duration::from_secs(5),
            self.mongo.get_timeline(tenant_id, factory_id, ticket_id),
        )
        .await
        {
            Ok(Ok(events)) => events,
            Ok(Err(err)) => {
                tracing::error!(error = %err, "mongo timeline query failed");
                return Err(ApiError::dependency_unavailable("mongo"));
            }
            Err(_) => {
                tracing::error!("mongo timeline query timed out");
                return Err(ApiError::dependency_unavailable("mongo"));
            }
        };
        Ok(TimelineResponse {
            ticket_id: ticket_id.to_string(),
            derived: true,
            events,
        })
    }

    /// Lists tickets in one factory using a keyset cursor ordered by
    /// `created_at DESC, id DESC`.
    pub async fn list_tickets(
        &self,
        query: ListTicketsQuery,
    ) -> Result<TicketListPage, ApiError> {
        let limit = query.limit.clamp(1, 100);
        let fetch_limit = i64::from(limit) + 1;
        let status = query.status.map(|status| status.as_str().to_string());
        let before_created_at = query.before.map(|cursor| cursor.created_at);
        let before_id = query.before.map(|cursor| cursor.id);

        let rows = sqlx::query_as::<_, TicketRow>(
            "SELECT id, tenant_id, factory_id, asset_id, status, cycle_no, version, created_at, updated_at \
             FROM tickets \
             WHERE tenant_id = $1 AND factory_id = $2 \
               AND ($3::text IS NULL OR status = $3) \
               AND ($4::uuid IS NULL OR asset_id = $4) \
               AND ($5::timestamptz IS NULL OR (created_at, id) < ($5, $6::uuid)) \
             ORDER BY created_at DESC, id DESC \
             LIMIT $7",
        )
        .bind(query.tenant_id)
        .bind(query.factory_id)
        .bind(status.as_deref())
        .bind(query.asset_id)
        .bind(before_created_at)
        .bind(before_id)
        .bind(fetch_limit)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list tickets", err))?;

        let keep = limit as usize;
        let has_more = rows.len() > keep;
        let kept = if has_more { &rows[..keep] } else { &rows[..] };
        let tickets = kept.iter().map(ticket_summary).collect();
        let next_before = if has_more {
            kept.last().map(|row| ListCursor {
                created_at: row.created_at,
                id: row.id,
            })
        } else {
            None
        };
        Ok(TicketListPage {
            tickets,
            next_before,
        })
    }

    /// Returns true when the tenant exists.
    pub async fn tenant_exists(&self, tenant_id: Uuid) -> Result<bool, ApiError> {
        let row = sqlx::query_scalar::<_, i32>("SELECT 1 FROM tenants WHERE id = $1")
            .bind(tenant_id)
            .fetch_optional(&self.pg)
            .await
            .map_err(|err| map_sqlx_error("check tenant existence", err))?;
        Ok(row.is_some())
    }

    /// Reads one tenant by ID.
    pub async fn get_tenant(&self, tenant_id: Uuid) -> Result<TenantRecord, ApiError> {
        let row = sqlx::query_as::<_, TenantRow>(
            "SELECT id, name, created_at FROM tenants WHERE id = $1",
        )
        .bind(tenant_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("get tenant", err))?
        .ok_or_else(|| ApiError::not_found("tenant not found"))?;
        Ok(tenant_record(row))
    }

    /// Reads one factory within a tenant.
    pub async fn get_factory(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<FactoryRecord, ApiError> {
        let row = sqlx::query_as::<_, FactoryRow>(
            "SELECT id, tenant_id, name, timezone, language, currency, created_at \
             FROM factories WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("get factory", err))?
        .ok_or_else(|| ApiError::not_found("factory not found"))?;
        Ok(factory_record(row))
    }

    /// Reads one asset within a factory.
    pub async fn get_asset(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        asset_id: Uuid,
    ) -> Result<AssetRecord, ApiError> {
        let row = sqlx::query_as::<_, AssetRow>(
            "SELECT id, tenant_id, factory_id, name, description, line, location, \
                    criticality, qr_code, created_at \
             FROM assets WHERE tenant_id = $1 AND factory_id = $2 AND id = $3",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .bind(asset_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("get asset", err))?
        .ok_or_else(|| ApiError::not_found("asset not found"))?;
        Ok(asset_record(row))
    }

    /// Reads one asset by exact QR code within a factory.
    pub async fn get_asset_by_qr(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        qr_code: &str,
    ) -> Result<AssetRecord, ApiError> {
        let row = sqlx::query_as::<_, AssetRow>(
            "SELECT id, tenant_id, factory_id, name, description, line, location, \
                    criticality, qr_code, created_at \
             FROM assets WHERE tenant_id = $1 AND factory_id = $2 AND qr_code = $3",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .bind(qr_code)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("get asset by qr", err))?
        .ok_or_else(|| ApiError::not_found("asset not found"))?;
        Ok(asset_record(row))
    }

    /// Lists tenants using a keyset cursor ordered by `created_at DESC, id DESC`.
    pub async fn list_tenants(
        &self,
        query: ListTenantsQuery,
    ) -> Result<TenantListPage, ApiError> {
        let limit = query.limit.clamp(1, 100);
        let fetch_limit = i64::from(limit) + 1;
        let before_created_at = query.before.map(|cursor| cursor.created_at);
        let before_id = query.before.map(|cursor| cursor.id);

        let rows = sqlx::query_as::<_, TenantRow>(
            "SELECT id, name, created_at FROM tenants \
             WHERE ($1::timestamptz IS NULL OR (created_at, id) < ($1, $2::uuid)) \
             ORDER BY created_at DESC, id DESC \
             LIMIT $3",
        )
        .bind(before_created_at)
        .bind(before_id)
        .bind(fetch_limit)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list tenants", err))?;

        let keep = limit as usize;
        let has_more = rows.len() > keep;
        let kept = if has_more { &rows[..keep] } else { &rows[..] };
        let next_before = if has_more {
            kept.last().map(|row| ListCursor {
                created_at: row.created_at,
                id: row.id,
            })
        } else {
            None
        };
        Ok(TenantListPage {
            tenants: kept.iter().cloned().map(tenant_record).collect(),
            next_before,
        })
    }

    /// Lists factories in one tenant ordered by `created_at DESC, id DESC`.
    pub async fn list_factories(
        &self,
        query: ListFactoriesQuery,
    ) -> Result<FactoryListPage, ApiError> {
        let limit = query.limit.clamp(1, 100);
        let fetch_limit = i64::from(limit) + 1;
        let before_created_at = query.before.map(|cursor| cursor.created_at);
        let before_id = query.before.map(|cursor| cursor.id);

        let rows = sqlx::query_as::<_, FactoryRow>(
            "SELECT id, tenant_id, name, timezone, language, currency, created_at \
             FROM factories \
             WHERE tenant_id = $1 \
               AND ($2::timestamptz IS NULL OR (created_at, id) < ($2, $3::uuid)) \
             ORDER BY created_at DESC, id DESC \
             LIMIT $4",
        )
        .bind(query.tenant_id)
        .bind(before_created_at)
        .bind(before_id)
        .bind(fetch_limit)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list factories", err))?;

        let keep = limit as usize;
        let has_more = rows.len() > keep;
        let kept = if has_more { &rows[..keep] } else { &rows[..] };
        let next_before = if has_more {
            kept.last().map(|row| ListCursor {
                created_at: row.created_at,
                id: row.id,
            })
        } else {
            None
        };
        Ok(FactoryListPage {
            factories: kept.iter().cloned().map(factory_record).collect(),
            next_before,
        })
    }

    /// Replaces an asset's QR code (damaged-label replacement). The QR value
    /// stays one-to-one within the factory; a duplicate is a conflict.
    pub async fn update_asset_qr(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        asset_id: Uuid,
        qr_code: &str,
    ) -> Result<AssetRecord, ApiError> {
        let update = sqlx::query_as::<_, AssetRow>(
            "UPDATE assets SET qr_code = $4 \
             WHERE tenant_id = $1 AND factory_id = $2 AND id = $3 \
             RETURNING id, tenant_id, factory_id, name, description, line, location, \
                       criticality, qr_code, created_at",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .bind(asset_id)
        .bind(qr_code)
        .fetch_optional(&self.pg)
        .await;
        let row = match update {
            Ok(row) => row.ok_or_else(|| ApiError::not_found("asset not found"))?,
            Err(err) if is_unique_violation(&err) => {
                return Err(ApiError::qr_code_conflict(qr_code));
            }
            Err(err) => return Err(map_sqlx_error("update asset qr", err)),
        };
        Ok(asset_record(row))
    }

    /// Lists assets in one factory ordered by `created_at DESC, id DESC`.
    pub async fn list_assets(
        &self,
        query: ListAssetsQuery,
    ) -> Result<AssetListPage, ApiError> {
        let limit = query.limit.clamp(1, 100);
        let fetch_limit = i64::from(limit) + 1;
        let before_created_at = query.before.map(|cursor| cursor.created_at);
        let before_id = query.before.map(|cursor| cursor.id);

        let rows = sqlx::query_as::<_, AssetRow>(
            "SELECT id, tenant_id, factory_id, name, description, line, location, \
                    criticality, qr_code, created_at \
             FROM assets \
             WHERE tenant_id = $1 AND factory_id = $2 \
               AND ($3::timestamptz IS NULL OR (created_at, id) < ($3, $4::uuid)) \
             ORDER BY created_at DESC, id DESC \
             LIMIT $5",
        )
        .bind(query.tenant_id)
        .bind(query.factory_id)
        .bind(before_created_at)
        .bind(before_id)
        .bind(fetch_limit)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list assets", err))?;

        let keep = limit as usize;
        let has_more = rows.len() > keep;
        let kept = if has_more { &rows[..keep] } else { &rows[..] };
        let next_before = if has_more {
            kept.last().map(|row| ListCursor {
                created_at: row.created_at,
                id: row.id,
            })
        } else {
            None
        };
        Ok(AssetListPage {
            assets: kept.iter().cloned().map(asset_record).collect(),
            next_before,
        })
    }

    /// Lists notification outbox rows in one factory ordered by
    /// `created_at DESC, outbox_id DESC`.
    pub async fn list_notifications(
        &self,
        query: ListNotificationsQuery,
    ) -> Result<NotificationListPage, ApiError> {
        let limit = query.limit.clamp(1, 100);
        let fetch_limit = i64::from(limit) + 1;
        let before_created_at = query.before.map(|cursor| cursor.created_at);
        let before_id = query.before.map(|cursor| cursor.id);

        let rows = sqlx::query_as::<_, NotificationOutboxRow>(
            "SELECT outbox_id, COALESCE(event_id, escalation_event_id::text) AS event_id, \
                    purpose, tenant_id, factory_id, ticket_id, cycle_no, \
                    recipient, state, attempt_count, next_attempt_at, last_error, \
                    created_at, updated_at \
             FROM notification_outbox \
             WHERE tenant_id = $1 AND factory_id = $2 \
               AND ($3::text IS NULL OR state = $3) \
               AND ($4::uuid IS NULL OR ticket_id = $4) \
               AND ($5::timestamptz IS NULL OR (created_at, outbox_id) < ($5, $6::uuid)) \
             ORDER BY created_at DESC, outbox_id DESC \
             LIMIT $7",
        )
        .bind(query.tenant_id)
        .bind(query.factory_id)
        .bind(query.state.as_deref())
        .bind(query.ticket_id)
        .bind(before_created_at)
        .bind(before_id)
        .bind(fetch_limit)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list notifications", err))?;

        let keep = limit as usize;
        let has_more = rows.len() > keep;
        let kept = if has_more { &rows[..keep] } else { &rows[..] };
        let next_before = if has_more {
            kept.last().map(|row| ListCursor {
                created_at: row.created_at,
                id: row.outbox_id,
            })
        } else {
            None
        };
        Ok(NotificationListPage {
            notifications: kept.iter().cloned().map(notification_record).collect(),
            next_before,
        })
    }

    /// Creates one notification recipient row; the unique index keeps a
    /// purpose/destination pair one-to-one within the factory.
    pub async fn create_notification_recipient(
        &self,
        cmd: CreateNotificationRecipientCommand,
    ) -> Result<NotificationRecipientRecord, ApiError> {
        let factory_exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM factories WHERE tenant_id = $1 AND id = $2",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("check factory existence", err))?;
        if factory_exists.is_none() {
            return Err(ApiError::not_found("factory not found"));
        }

        let now = Utc::now();
        let insert = sqlx::query_as::<_, NotificationRecipientRow>(
            "INSERT INTO notification_recipients \
             (recipient_id, tenant_id, factory_id, purpose, channel, destination, display_name, \
              is_active, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, 'whatsapp', $5, $6, true, $7, $7) \
             RETURNING recipient_id, purpose, channel, destination, display_name, is_active, \
                       created_at, updated_at",
        )
        .bind(Uuid::new_v4())
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(&cmd.purpose)
        .bind(&cmd.destination)
        .bind(&cmd.display_name)
        .bind(now)
        .fetch_one(&self.pg)
        .await;

        let row = match insert {
            Ok(row) => row,
            Err(err) if is_unique_violation(&err) => {
                return Err(ApiError::recipient_conflict(&cmd.purpose, &cmd.destination));
            }
            Err(err) => return Err(map_sqlx_error("create notification recipient", err)),
        };
        Ok(notification_recipient_record(row))
    }

    /// Lists every recipient row in one factory, inactive rows included.
    pub async fn list_notification_recipients(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<Vec<NotificationRecipientRecord>, ApiError> {
        let rows = sqlx::query_as::<_, NotificationRecipientRow>(
            "SELECT recipient_id, purpose, channel, destination, display_name, is_active, \
                    created_at, updated_at \
             FROM notification_recipients \
             WHERE tenant_id = $1 AND factory_id = $2 \
             ORDER BY purpose ASC, destination ASC",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list notification recipients", err))?;
        Ok(rows
            .into_iter()
            .map(notification_recipient_record)
            .collect())
    }

    /// Deletes one recipient row; a missing row is a 404.
    pub async fn delete_notification_recipient(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        recipient_id: Uuid,
    ) -> Result<(), ApiError> {
        let result = sqlx::query(
            "DELETE FROM notification_recipients \
             WHERE tenant_id = $1 AND factory_id = $2 AND recipient_id = $3",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .bind(recipient_id)
        .execute(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("delete notification recipient", err))?;
        if result.rows_affected() == 0 {
            return Err(ApiError::not_found("recipient not found"));
        }
        Ok(())
    }

    /// Reads the per-factory escalation settings, when configured.
    pub async fn get_escalation_settings(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<Option<EscalationSettingsRecord>, ApiError> {
        let row = sqlx::query_as::<_, EscalationSettingsRow>(
            "SELECT tenant_id, factory_id, threshold_minutes, enabled, created_at, updated_at \
             FROM escalation_settings \
             WHERE tenant_id = $1 AND factory_id = $2",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("get escalation settings", err))?;
        Ok(row.map(escalation_settings_record))
    }

    /// Inserts or updates the per-factory escalation settings.
    pub async fn upsert_escalation_settings(
        &self,
        cmd: UpsertEscalationSettingsCommand,
    ) -> Result<EscalationSettingsRecord, ApiError> {
        let factory_exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM factories WHERE tenant_id = $1 AND id = $2",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("check factory existence", err))?;
        if factory_exists.is_none() {
            return Err(ApiError::not_found("factory not found"));
        }

        let now = Utc::now();
        let row = sqlx::query_as::<_, EscalationSettingsRow>(
            "INSERT INTO escalation_settings \
             (tenant_id, factory_id, threshold_minutes, enabled, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $5) \
             ON CONFLICT (tenant_id, factory_id) DO UPDATE SET \
                 threshold_minutes = EXCLUDED.threshold_minutes, \
                 enabled = EXCLUDED.enabled, \
                 updated_at = EXCLUDED.updated_at \
             RETURNING tenant_id, factory_id, threshold_minutes, enabled, created_at, updated_at",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.threshold_minutes)
        .bind(cmd.enabled)
        .bind(now)
        .fetch_one(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("upsert escalation settings", err))?;
        Ok(escalation_settings_record(row))
    }

    /// Lists the business-hour windows of one factory ordered by ISO weekday.
    pub async fn list_business_hours(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<Vec<BusinessHourEntry>, ApiError> {
        let rows = sqlx::query_as::<_, BusinessHourRow>(
            "SELECT day_of_week, start_minute, end_minute \
             FROM business_hours \
             WHERE tenant_id = $1 AND factory_id = $2 \
             ORDER BY day_of_week ASC",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list business hours", err))?;
        Ok(rows
            .into_iter()
            .map(|row| BusinessHourEntry {
                day_of_week: row.day_of_week,
                start_minute: row.start_minute,
                end_minute: row.end_minute,
            })
            .collect())
    }

    /// Replaces the full business-hours set of one factory in one
    /// transaction; an empty set clears all windows (escalation then never
    /// fires, because evaluation requires configured business hours).
    pub async fn replace_business_hours(
        &self,
        cmd: ReplaceBusinessHoursCommand,
    ) -> Result<Vec<BusinessHourEntry>, ApiError> {
        let factory_exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM factories WHERE tenant_id = $1 AND id = $2",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("check factory existence", err))?;
        if factory_exists.is_none() {
            return Err(ApiError::not_found("factory not found"));
        }

        let mut tx = self
            .pg
            .begin()
            .await
            .map_err(|err| map_sqlx_error("begin replace business hours transaction", err))?;
        sqlx::query("DELETE FROM business_hours WHERE tenant_id = $1 AND factory_id = $2")
            .bind(cmd.tenant_id)
            .bind(cmd.factory_id)
            .execute(&mut *tx)
            .await
            .map_err(|err| map_sqlx_error("clear business hours", err))?;
        for entry in &cmd.entries {
            sqlx::query(
                "INSERT INTO business_hours \
                 (tenant_id, factory_id, day_of_week, start_minute, end_minute, created_at) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(cmd.tenant_id)
            .bind(cmd.factory_id)
            .bind(entry.day_of_week)
            .bind(entry.start_minute)
            .bind(entry.end_minute)
            .bind(Utc::now())
            .execute(&mut *tx)
            .await
            .map_err(|err| map_sqlx_error("insert business hours", err))?;
        }
        tx.commit()
            .await
            .map_err(|err| map_sqlx_error("commit replace business hours", err))?;
        // Read back through the list endpoint's own ordering.
        self.list_business_hours(cmd.tenant_id, cmd.factory_id).await
    }

    /// Lists the holidays of one factory ordered by date.
    pub async fn list_holidays(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<Vec<HolidayRecord>, ApiError> {
        let rows = sqlx::query_as::<_, HolidayRow>(
            "SELECT holiday_date, note, created_at \
             FROM factory_holidays \
             WHERE tenant_id = $1 AND factory_id = $2 \
             ORDER BY holiday_date ASC",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list holidays", err))?;
        Ok(rows.into_iter().map(holiday_record).collect())
    }

    /// Adds one factory-local holiday date.
    pub async fn add_holiday(&self, cmd: AddHolidayCommand) -> Result<HolidayRecord, ApiError> {
        let factory_exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM factories WHERE tenant_id = $1 AND id = $2",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("check factory existence", err))?;
        if factory_exists.is_none() {
            return Err(ApiError::not_found("factory not found"));
        }

        let insert = sqlx::query_as::<_, HolidayRow>(
            "INSERT INTO factory_holidays (tenant_id, factory_id, holiday_date, note, created_at) \
             VALUES ($1, $2, $3, $4, $5) \
             RETURNING holiday_date, note, created_at",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.holiday_date)
        .bind(&cmd.note)
        .bind(Utc::now())
        .fetch_one(&self.pg)
        .await;

        let row = match insert {
            Ok(row) => row,
            Err(err) if is_unique_violation(&err) => {
                let date_text = cmd.holiday_date.format("%Y-%m-%d").to_string();
                return Err(ApiError::holiday_conflict(&date_text));
            }
            Err(err) => return Err(map_sqlx_error("add holiday", err)),
        };
        Ok(holiday_record(row))
    }

    /// Deletes one factory-local holiday date; a missing date is a 404.
    pub async fn delete_holiday(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        holiday_date: chrono::NaiveDate,
    ) -> Result<(), ApiError> {
        let result = sqlx::query(
            "DELETE FROM factory_holidays \
             WHERE tenant_id = $1 AND factory_id = $2 AND holiday_date = $3",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .bind(holiday_date)
        .execute(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("delete holiday", err))?;
        if result.rows_affected() == 0 {
            return Err(ApiError::not_found("holiday not found"));
        }
        Ok(())
    }

    /// Atomically leases dispatchable notification rows to the caller in one
    /// statement: eligible rows (`pending` with no unmet retry time,
    /// `retry_scheduled` past its backoff, or a `claimed` row whose lease
    /// expired) are selected oldest-first with `FOR UPDATE SKIP LOCKED`,
    /// flipped to `claimed`, and their attempt counter incremented. Rows
    /// with an empty recipient are never claimable (no destination was
    /// configured when the event was enqueued). `next_attempt_at` doubles as
    /// the lease deadline for claimed rows. Memory stays bounded by the
    /// caller-provided limit; nothing is cached in Redis.
    pub async fn claim_notifications(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        limit: u32,
        lease_seconds: u32,
    ) -> Result<Vec<ClaimedNotificationRecord>, ApiError> {
        let now = Utc::now();
        let lease_deadline = now + chrono::Duration::seconds(i64::from(lease_seconds));
        let rows = sqlx::query_as::<_, ClaimedNotificationRow>(
            "WITH eligible AS ( \
                 SELECT c.outbox_id \
                 FROM notification_outbox c \
                 WHERE c.tenant_id = $1 AND c.factory_id = $2 \
                   AND c.recipient <> '' \
                   AND ( \
                       (c.state = 'pending' AND (c.next_attempt_at IS NULL OR c.next_attempt_at <= $4::timestamptz)) \
                       OR (c.state IN ('retry_scheduled', 'claimed') AND c.next_attempt_at <= $4::timestamptz) \
                   ) \
                   AND ( \
                       c.purpose <> 'escalation' \
                       OR EXISTS ( \
                           SELECT 1 FROM tickets et \
                           JOIN ticket_cycles etc \
                             ON etc.ticket_id = et.id AND etc.cycle_no = c.cycle_no \
                           WHERE et.tenant_id = c.tenant_id \
                             AND et.factory_id = c.factory_id \
                             AND et.id = c.ticket_id \
                             AND et.status IN ('New', 'Reopened') \
                             AND et.cycle_no = c.cycle_no \
                             AND etc.acknowledged_at IS NULL \
                             AND etc.ended_at IS NULL \
                       ) \
                   ) \
                 ORDER BY c.created_at ASC, c.outbox_id ASC \
                 LIMIT $5 \
                 FOR UPDATE SKIP LOCKED \
             ), claimed AS ( \
                 UPDATE notification_outbox o \
                 SET state = 'claimed', \
                     attempt_count = o.attempt_count + 1, \
                     next_attempt_at = $3::timestamptz, \
                     updated_at = $4::timestamptz \
                 FROM eligible \
                 WHERE o.outbox_id = eligible.outbox_id \
                 RETURNING o.outbox_id, \
                           COALESCE(o.event_id, o.escalation_event_id::text) AS event_id, \
                           o.purpose, o.tenant_id, o.factory_id, \
                           o.ticket_id, o.cycle_no, o.recipient, o.state, o.attempt_count, \
                           o.next_attempt_at, o.last_error, o.created_at, o.updated_at \
             ) \
             SELECT claimed.outbox_id, claimed.event_id, claimed.purpose, claimed.tenant_id, \
                    claimed.factory_id, claimed.ticket_id, t.asset_id, claimed.cycle_no, \
                    claimed.recipient, claimed.state, claimed.attempt_count, \
                    claimed.next_attempt_at, claimed.last_error, claimed.created_at, \
                    claimed.updated_at \
             FROM claimed \
             JOIN tickets t ON t.tenant_id = claimed.tenant_id \
                           AND t.factory_id = claimed.factory_id \
                           AND t.id = claimed.ticket_id \
             ORDER BY claimed.created_at ASC, claimed.outbox_id ASC",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .bind(lease_deadline)
        .bind(now)
        .bind(i64::from(limit))
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("claim notifications", err))?;
        Ok(rows.into_iter().map(claimed_notification_record).collect())
    }

    /// Records a dispatcher outcome for one claimed row. `sent` closes the
    /// row; `failed_permanent` closes it with the sanitized error; `retry`
    /// schedules a new attempt after the fixed backoff unless the attempt
    /// budget is exhausted, in which case the row becomes `failed_permanent`
    /// in the same statement. A row that is not currently `claimed` is a
    /// `409 dispatch_conflict`; a missing row is a `404`.
    pub async fn record_dispatch_outcome(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
        outbox_id: Uuid,
        result: &str,
        error: Option<&str>,
    ) -> Result<NotificationOutboxRecord, ApiError> {
        let now = Utc::now();
        let retry_from = now + chrono::Duration::seconds(RETRY_BACKOFF_SECONDS);
        // The state transition itself lives in the SQL CASE below so that an
        // exhausted retry budget fails permanently in the same statement.
        let (next_attempt, last_error): (Option<DateTime<Utc>>, Option<String>) = match result {
            "sent" => (None, None),
            "failed_permanent" => (None, error.map(str::to_string)),
            "retry" => (Some(retry_from), error.map(str::to_string)),
            _ => {
                return Err(ApiError::invalid_request(
                    "result must be sent, retry, or failed_permanent",
                ))
            }
        };

        let row = sqlx::query_as::<_, NotificationOutboxRow>(
            "UPDATE notification_outbox \
             SET state = CASE \
                     WHEN $5::text = 'sent' THEN 'sent' \
                     WHEN $5::text = 'failed_permanent' THEN 'failed_permanent' \
                     WHEN $5::text = 'retry' AND attempt_count >= $6 THEN 'failed_permanent' \
                     ELSE 'retry_scheduled' \
                 END, \
                 next_attempt_at = CASE \
                     WHEN $5::text = 'retry' AND attempt_count >= $6 \
                         THEN NULL \
                     WHEN $7::timestamptz IS NULL THEN NULL \
                     ELSE $7::timestamptz \
                 END, \
                 last_error = $8, \
                 updated_at = $4::timestamptz \
             WHERE tenant_id = $1 AND factory_id = $2 AND outbox_id = $3 AND state = 'claimed' \
             RETURNING outbox_id, COALESCE(event_id, escalation_event_id::text) AS event_id, \
                       purpose, tenant_id, factory_id, ticket_id, cycle_no, \
                       recipient, state, attempt_count, next_attempt_at, last_error, \
                       created_at, updated_at",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .bind(outbox_id)
        .bind(now)
        .bind(result)
        .bind(MAX_DISPATCH_ATTEMPTS)
        .bind(next_attempt)
        .bind(last_error)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("record dispatch outcome", err))?;

        let Some(row) = row else {
            // Distinguish a missing row from a state conflict.
            let exists = sqlx::query_scalar::<_, i32>(
                "SELECT 1 FROM notification_outbox \
                 WHERE tenant_id = $1 AND factory_id = $2 AND outbox_id = $3",
            )
            .bind(tenant_id)
            .bind(factory_id)
            .bind(outbox_id)
            .fetch_optional(&self.pg)
            .await
            .map_err(|err| map_sqlx_error("check notification before outcome", err))?;
            if exists.is_none() {
                return Err(ApiError::not_found("notification not found"));
            }
            return Err(ApiError::dispatch_conflict(&outbox_id.to_string()));
        };
        Ok(notification_record(row))
    }

    /// Computes the owner-summary ticket metrics for one factory in a single
    /// PostgreSQL aggregate query (no rows are buffered in application
    /// memory, and nothing is cached in Redis).
    /// Creates one PM checklist item linked to an asset in the factory.
    pub async fn create_pm_item(
        &self,
        cmd: CreatePmItemCommand,
    ) -> Result<PmItemRecord, ApiError> {
        let asset_exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM assets WHERE tenant_id = $1 AND factory_id = $2 AND id = $3",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.asset_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("check asset for PM item", err))?;
        if asset_exists.is_none() {
            return Err(ApiError::not_found("asset not found"));
        }
        let now = Utc::now();
        let row = sqlx::query_as::<_, PmItemRow>(
            "INSERT INTO pm_items \
             (id, tenant_id, factory_id, asset_id, description, due_date, status, note, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, 'not_done', $7, $8, $8) \
             RETURNING id, tenant_id, factory_id, asset_id, description, due_date, status, \
                       completed_on, completed_by, note, created_at, updated_at",
        )
        .bind(Uuid::new_v4())
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.asset_id)
        .bind(&cmd.description)
        .bind(cmd.due_date)
        .bind(&cmd.note)
        .bind(now)
        .fetch_one(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("create PM item", err))?;
        Ok(pm_item_record(row))
    }

    /// Lists PM items in one factory, optionally filtered by status/overdue
    /// (evaluated against today in the factory timezone) and asset.
    pub async fn list_pm_items(
        &self,
        query: ListPmItemsQuery,
    ) -> Result<PmItemListPage, ApiError> {
        let limit = query.limit.clamp(1, 100);
        let fetch_limit = i64::from(limit) + 1;
        let before_created_at = query.before.map(|cursor| cursor.created_at);
        let before_id = query.before.map(|cursor| cursor.id);
        let now = Utc::now();
        let rows = sqlx::query_as::<_, PmItemRow>(
            "SELECT p.id, p.tenant_id, p.factory_id, p.asset_id, p.description, p.due_date, \
                    p.status, p.completed_on, p.completed_by, p.note, p.created_at, p.updated_at \
             FROM pm_items p \
             JOIN factories f ON f.tenant_id = p.tenant_id AND f.id = p.factory_id \
             LEFT JOIN pg_timezone_names tz ON tz.name = f.timezone \
             WHERE p.tenant_id = $1 AND p.factory_id = $2 \
               AND ($3::text IS NULL \
                    OR ($3 = 'not_done' AND p.status = 'not_done') \
                    OR ($3 = 'done' AND p.status = 'done') \
                    OR ($3 = 'overdue' AND p.status = 'not_done' \
                        AND tz.name IS NOT NULL \
                        AND p.due_date < ($5::timestamptz AT TIME ZONE tz.name)::date)) \
               AND ($4::uuid IS NULL OR p.asset_id = $4) \
               AND ($6::timestamptz IS NULL OR (p.created_at, p.id) < ($6, $7::uuid)) \
             ORDER BY p.created_at DESC, p.id DESC \
             LIMIT $8",
        )
        .bind(query.tenant_id)
        .bind(query.factory_id)
        .bind(query.status.as_deref())
        .bind(query.asset_id)
        .bind(now)
        .bind(before_created_at)
        .bind(before_id)
        .bind(fetch_limit)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list PM items", err))?;

        let keep = limit as usize;
        let has_more = rows.len() > keep;
        let kept = if has_more { &rows[..keep] } else { &rows[..] };
        let next_before = if has_more {
            kept.last().map(|row| ListCursor {
                created_at: row.created_at,
                id: row.id,
            })
        } else {
            None
        };
        Ok(PmItemListPage {
            items: kept.iter().cloned().map(pm_item_record).collect(),
            next_before,
        })
    }

    /// Marks one incomplete PM item done with completion date and completer;
    /// completing an already complete item is a conflict.
    pub async fn complete_pm_item(
        &self,
        cmd: CompletePmItemCommand,
    ) -> Result<PmItemRecord, ApiError> {
        let mut tx = self
            .pg
            .begin()
            .await
            .map_err(|err| map_sqlx_error("begin complete PM item transaction", err))?;
        let current = sqlx::query_scalar::<_, String>(
            "SELECT status FROM pm_items \
             WHERE tenant_id = $1 AND factory_id = $2 AND id = $3 \
             FOR UPDATE",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.pm_item_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| map_sqlx_error("lock PM item", err))?;
        match current.as_deref() {
            None => return Err(ApiError::not_found("PM item not found")),
            Some("done") => {
                return Err(ApiError::pm_item_conflict(&cmd.pm_item_id.to_string()))
            }
            Some(_) => {}
        }
        let row = sqlx::query_as::<_, PmItemRow>(
            "UPDATE pm_items \
             SET status = 'done', completed_on = $4, completed_by = $5, \
                 note = COALESCE($6, note), updated_at = $7 \
             WHERE tenant_id = $1 AND factory_id = $2 AND id = $3 \
             RETURNING id, tenant_id, factory_id, asset_id, description, due_date, status, \
                       completed_on, completed_by, note, created_at, updated_at",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.pm_item_id)
        .bind(cmd.completed_on)
        .bind(&cmd.completed_by)
        .bind(cmd.note.as_deref())
        .bind(Utc::now())
        .fetch_one(&mut *tx)
        .await
        .map_err(|err| map_sqlx_error("complete PM item", err))?;
        tx.commit()
            .await
            .map_err(|err| map_sqlx_error("commit complete PM item", err))?;
        Ok(pm_item_record(row))
    }

    /// Reads the per-factory owner-summary cadence schedule, when configured.
    pub async fn get_owner_summary_schedule(
        &self,
        tenant_id: Uuid,
        factory_id: Uuid,
    ) -> Result<Option<OwnerSummaryScheduleRecord>, ApiError> {
        let row = sqlx::query_as::<_, OwnerSummaryScheduleRow>(
            "SELECT tenant_id, factory_id, cadence_days, lookback_days, enabled, \
                    last_generated_at, created_at, updated_at \
             FROM owner_summary_schedules \
             WHERE tenant_id = $1 AND factory_id = $2",
        )
        .bind(tenant_id)
        .bind(factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("get owner summary schedule", err))?;
        Ok(row.map(owner_summary_schedule_record))
    }

    /// Inserts or updates the per-factory owner-summary cadence schedule.
    pub async fn upsert_owner_summary_schedule(
        &self,
        cmd: UpsertOwnerSummaryScheduleCommand,
    ) -> Result<OwnerSummaryScheduleRecord, ApiError> {
        let factory_exists = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM factories WHERE tenant_id = $1 AND id = $2",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("check factory existence", err))?;
        if factory_exists.is_none() {
            return Err(ApiError::not_found("factory not found"));
        }
        let now = Utc::now();
        let row = sqlx::query_as::<_, OwnerSummaryScheduleRow>(
            "INSERT INTO owner_summary_schedules \
             (tenant_id, factory_id, cadence_days, lookback_days, enabled, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $6) \
             ON CONFLICT (tenant_id, factory_id) DO UPDATE SET \
                 cadence_days = EXCLUDED.cadence_days, \
                 lookback_days = EXCLUDED.lookback_days, \
                 enabled = EXCLUDED.enabled, \
                 updated_at = EXCLUDED.updated_at \
             RETURNING tenant_id, factory_id, cadence_days, lookback_days, enabled, \
                       last_generated_at, created_at, updated_at",
        )
        .bind(cmd.tenant_id)
        .bind(cmd.factory_id)
        .bind(cmd.cadence_days)
        .bind(cmd.lookback_days)
        .bind(cmd.enabled)
        .bind(now)
        .fetch_one(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("upsert owner summary schedule", err))?;
        Ok(owner_summary_schedule_record(row))
    }

    /// Lists persisted owner-summary deliveries newest first with keyset paging.
    pub async fn list_owner_summary_deliveries(
        &self,
        query: ListOwnerSummaryDeliveriesQuery,
    ) -> Result<OwnerSummaryDeliveryListPage, ApiError> {
        let limit = query.limit.clamp(1, 100);
        let fetch_limit = i64::from(limit) + 1;
        let before_generated_at = query.before.map(|cursor| cursor.created_at);
        let before_id = query.before.map(|cursor| cursor.id);
        let rows = sqlx::query_as::<_, OwnerSummaryDeliveryRow>(
            "SELECT delivery_id, tenant_id, factory_id, generated_at, as_of, \
                    window_from, lookback_days, summary \
             FROM owner_summary_deliveries \
             WHERE tenant_id = $1 AND factory_id = $2 \
               AND ($3::timestamptz IS NULL \
                    OR (generated_at, delivery_id) < ($3, $4::uuid)) \
             ORDER BY generated_at DESC, delivery_id DESC \
             LIMIT $5",
        )
        .bind(query.tenant_id)
        .bind(query.factory_id)
        .bind(before_generated_at)
        .bind(before_id)
        .bind(fetch_limit)
        .fetch_all(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("list owner summary deliveries", err))?;

        let keep = limit as usize;
        let has_more = rows.len() > keep;
        let kept = if has_more { &rows[..keep] } else { &rows[..] };
        let next_before = if has_more {
            kept.last().map(|row| ListCursor {
                created_at: row.generated_at,
                id: row.delivery_id,
            })
        } else {
            None
        };
        let mut deliveries = Vec::with_capacity(kept.len());
        for row in kept.iter().cloned() {
            deliveries.push(owner_summary_delivery_record(row)?);
        }
        Ok(OwnerSummaryDeliveryListPage {
            deliveries,
            next_before,
        })
    }

    pub async fn report_summary(
        &self,
        query: ReportSummaryQuery,
    ) -> Result<ReportSummaryRecord, ApiError> {
        compute_report_summary(&self.pg, &query).await
    }

    async fn resolve_creation_ledger_conflict(
        &self,
        event_id: &str,
        digest: &str,
        constraint: Option<&str>,
        source_submission_id: Option<&str>,
    ) -> Result<CommandResponse, ApiError> {
        let ledger = sqlx::query_as::<_, LedgerRow>(
            "SELECT payload_digest, outcome, error_code, result \
             FROM event_ledger WHERE event_id = $1",
        )
        .bind(event_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("read event ledger after creation conflict", err))?;
        if let Some(ledger) = ledger {
            // A concurrent request with the same event_id may surface either
            // the ledger primary key or the source-submission index first.
            return ledger_replay(event_id, ledger, digest);
        }
        if constraint == Some(CREATION_SOURCE_UNIQUE_INDEX) {
            let source = source_submission_id.unwrap_or("");
            return Err(ApiError::source_submission_conflict(source));
        }
        tracing::error!(
            constraint = constraint.unwrap_or("unknown"),
            "unexpected unique violation while recording ticket creation"
        );
        Err(ApiError::internal_error())
    }

    async fn replay_from_pool(
        &self,
        event_id: &str,
        digest: &str,
    ) -> Result<CommandResponse, ApiError> {
        let ledger = sqlx::query_as::<_, LedgerRow>(
            "SELECT payload_digest, outcome, error_code, result \
             FROM event_ledger WHERE event_id = $1",
        )
        .bind(event_id)
        .fetch_optional(&self.pg)
        .await
        .map_err(|err| map_sqlx_error("read event ledger after conflict", err))?
        .ok_or_else(ApiError::internal_error)?;
        ledger_replay(event_id, ledger, digest)
    }
}

/// Computes the owner-summary read model for one factory in PostgreSQL.
/// Shared by the HTTP read and the cadence worker that persists deliveries.
pub(crate) async fn compute_report_summary(
    pool: &PgPool,
    query: &ReportSummaryQuery,
) -> Result<ReportSummaryRecord, ApiError> {
    let window_from = query.as_of - chrono::Duration::days(i64::from(query.lookback_days));
    let row = sqlx::query_as::<_, SummaryRow>(
        "WITH scoped AS ( \
             SELECT id AS ticket_id, asset_id, status, cycle_no \
             FROM tickets WHERE tenant_id = $1 AND factory_id = $2 \
         ), window_cycles AS ( \
             SELECT tc.ticket_id, tc.opened_at, tc.acknowledged_at, tc.resolved_at, s.asset_id \
             FROM ticket_cycles tc JOIN scoped s ON s.ticket_id = tc.ticket_id \
             WHERE tc.opened_at >= $3 AND tc.opened_at <= $4 \
         ), current_cycles AS ( \
             SELECT s.status, tc.opened_at, tc.acknowledged_at \
             FROM scoped s \
             JOIN ticket_cycles tc ON tc.ticket_id = s.ticket_id AND tc.cycle_no = s.cycle_no \
         ), open_agg AS ( \
             SELECT \
                 count(*) FILTER (WHERE status <> 'Verified') AS open_count, \
                 percentile_cont(0.5) WITHIN GROUP ( \
                     ORDER BY EXTRACT(EPOCH FROM ($4::timestamptz - opened_at))::double precision \
                 ) FILTER (WHERE status <> 'Verified') AS open_median, \
                 (max(EXTRACT(EPOCH FROM ($4::timestamptz - opened_at))) \
                     FILTER (WHERE status <> 'Verified'))::bigint AS open_oldest, \
                 count(*) FILTER (WHERE status = 'New') AS n_new, \
                 count(*) FILTER (WHERE status = 'Acknowledged') AS n_acknowledged, \
                 count(*) FILTER (WHERE status = 'Resolved') AS n_resolved, \
                 count(*) FILTER (WHERE status = 'Reopened') AS n_reopened, \
                 count(*) FILTER (WHERE status = 'Verified') AS n_verified, \
                 count(*) FILTER (WHERE acknowledged_at IS NULL) AS unacknowledged \
             FROM current_cycles \
         ), first_open AS ( \
             SELECT asset_id, MIN(opened_at) AS first_open \
             FROM window_cycles GROUP BY asset_id \
         ), repeat_cycles AS ( \
             SELECT wc.ticket_id, wc.asset_id \
             FROM window_cycles wc JOIN first_open fo ON fo.asset_id = wc.asset_id \
             WHERE wc.opened_at > fo.first_open \
         ), local_ctx AS ( \
             SELECT ($4::timestamptz AT TIME ZONE tz.name)::date AS local_today, \
                    ($3::timestamptz AT TIME ZONE tz.name)::date AS window_from_local \
             FROM factories f \
             JOIN pg_timezone_names tz ON tz.name = f.timezone \
             WHERE f.tenant_id = $1 AND f.id = $2 \
         ), pm_overdue AS ( \
             SELECT count(*) FILTER (WHERE p.status = 'not_done' AND p.due_date < c.local_today) AS pm_overdue_count, \
                    (max(c.local_today - p.due_date) \
                        FILTER (WHERE p.status = 'not_done' AND p.due_date < c.local_today))::integer AS pm_oldest_overdue \
             FROM pm_items p CROSS JOIN local_ctx c \
             WHERE p.tenant_id = $1 AND p.factory_id = $2 \
         ), pm_window AS ( \
             SELECT count(*) AS pm_due_count, \
                    count(*) FILTER (WHERE p.status = 'done') AS pm_completed_count, \
                    count(*) FILTER (WHERE p.status = 'done' AND p.completed_on <= p.due_date) AS pm_on_time_count \
             FROM pm_items p CROSS JOIN local_ctx c \
             WHERE p.tenant_id = $1 AND p.factory_id = $2 \
               AND p.due_date >= c.window_from_local AND p.due_date <= c.local_today \
         ), delivery_agg AS ( \
             SELECT \
                 count(*) FILTER (WHERE state = 'failed_permanent') AS delivery_failed_permanent, \
                 count(*) FILTER (WHERE state IN ('pending', 'retry_scheduled', 'claimed') \
                                     AND attempt_count > 0) AS delivery_retrying, \
                 count(*) FILTER (WHERE state = 'blocked') AS delivery_blocked, \
                 count(*) FILTER (WHERE recipient = '') AS delivery_unaddressed, \
                 count(*) FILTER (WHERE state = 'sent' AND attempt_count > 1) AS delivery_recovered, \
                 count(*) FILTER (WHERE purpose = 'escalation' AND state = 'failed_permanent') AS escalation_failed_permanent, \
                 count(*) FILTER (WHERE purpose = 'escalation' AND state = 'sent' \
                                     AND attempt_count > 1) AS escalation_recovered \
             FROM notification_outbox \
             WHERE tenant_id = $1 AND factory_id = $2 \
               AND created_at >= $3 AND created_at <= $4 \
         ), escalation_agg AS ( \
             SELECT count(*) AS escalations_fired \
             FROM escalation_firings \
             WHERE tenant_id = $1 AND factory_id = $2 \
               AND fired_at >= $3 AND fired_at <= $4 \
         ) \
         SELECT \
             (SELECT count(*) FROM window_cycles WHERE acknowledged_at IS NOT NULL) AS ack_count, \
             (SELECT percentile_cont(0.5) WITHIN GROUP ( \
                 ORDER BY EXTRACT(EPOCH FROM (acknowledged_at - opened_at))::double precision \
             ) FROM window_cycles WHERE acknowledged_at IS NOT NULL) AS ack_median, \
             (SELECT count(*) FROM window_cycles WHERE resolved_at IS NOT NULL) AS res_count, \
             (SELECT percentile_cont(0.5) WITHIN GROUP ( \
                 ORDER BY EXTRACT(EPOCH FROM (resolved_at - opened_at))::double precision \
             ) FROM window_cycles WHERE resolved_at IS NOT NULL) AS res_median, \
             o.open_count, o.open_median, o.open_oldest, \
             o.n_new, o.n_acknowledged, o.n_resolved, o.n_reopened, o.n_verified, \
             o.unacknowledged, \
             (SELECT count(*) FROM repeat_cycles) AS repeat_count, \
             (SELECT count(DISTINCT ticket_id) FROM repeat_cycles) AS repeat_tickets, \
             (SELECT count(DISTINCT asset_id) FROM repeat_cycles) AS repeat_assets, \
             (SELECT pm_overdue_count FROM pm_overdue) AS pm_overdue_count, \
             (SELECT pm_oldest_overdue FROM pm_overdue) AS pm_oldest_overdue, \
             (SELECT pm_due_count FROM pm_window) AS pm_due_count, \
             (SELECT pm_completed_count FROM pm_window) AS pm_completed_count, \
             (SELECT pm_on_time_count FROM pm_window) AS pm_on_time_count, \
             (SELECT delivery_failed_permanent FROM delivery_agg) AS delivery_failed_permanent, \
             (SELECT delivery_retrying FROM delivery_agg) AS delivery_retrying, \
             (SELECT delivery_blocked FROM delivery_agg) AS delivery_blocked, \
             (SELECT delivery_unaddressed FROM delivery_agg) AS delivery_unaddressed, \
             (SELECT delivery_recovered FROM delivery_agg) AS delivery_recovered, \
             (SELECT escalations_fired FROM escalation_agg) AS escalations_fired, \
             (SELECT escalation_failed_permanent FROM delivery_agg) AS escalation_failed_permanent, \
             (SELECT escalation_recovered FROM delivery_agg) AS escalation_recovered \
         FROM open_agg o",
    )
    .bind(query.tenant_id)
    .bind(query.factory_id)
    .bind(window_from)
    .bind(query.as_of)
    .fetch_one(pool)
    .await
    .map_err(|err| map_sqlx_error("report summary", err))?;
    let completion_rate = if row.pm_due_count > 0 {
        Some(row.pm_completed_count as f64 / row.pm_due_count as f64)
    } else {
        None
    };
    let on_time_rate = if row.pm_completed_count > 0 {
        Some(row.pm_on_time_count as f64 / row.pm_completed_count as f64)
    } else {
        None
    };
    Ok(ReportSummaryRecord {
        tenant_id: query.tenant_id.to_string(),
        factory_id: query.factory_id.to_string(),
        as_of: format_ts(query.as_of),
        lookback_days: query.lookback_days,
        window_from: format_ts(window_from),
        acknowledgement_time_seconds: AcknowledgementStats {
            count: row.ack_count,
            median_seconds: row.ack_median,
            unacknowledged_cycles: row.unacknowledged,
        },
        resolution_time_seconds: ResolutionStats {
            count: row.res_count,
            median_seconds: row.res_median,
        },
        open_tickets: OpenTicketStats {
            count: row.open_count,
            median_age_seconds: row.open_median,
            oldest_age_seconds: row.open_oldest,
            by_status: OpenStatusCounts {
                new: row.n_new,
                acknowledged: row.n_acknowledged,
                resolved: row.n_resolved,
                reopened: row.n_reopened,
            },
        },
        closed_tickets: row.n_verified,
        repeat_breakdowns: RepeatBreakdownStats {
            count: row.repeat_count,
            affected_tickets: row.repeat_tickets,
            affected_assets: row.repeat_assets,
        },
        pm_overdue: PmOverdueStats {
            count: row.pm_overdue_count,
            oldest_days_overdue: row.pm_oldest_overdue,
        },
        pm_completion: PmCompletionStats {
            due_count: row.pm_due_count,
            completed_count: row.pm_completed_count,
            on_time_completed_count: row.pm_on_time_count,
            completion_rate,
            on_time_rate,
        },
        delivery: DeliveryStats {
            failed_permanent: row.delivery_failed_permanent,
            retrying: row.delivery_retrying,
            blocked: row.delivery_blocked,
            unaddressed: row.delivery_unaddressed,
            recovered: row.delivery_recovered,
        },
        escalations: EscalationStats {
            fired: row.escalations_fired,
            failed_permanent: row.escalation_failed_permanent,
            recovered: row.escalation_recovered,
        },
    })
}

fn creation_digest(cmd: &CreateTicketCommand) -> String {
    DigestInput {
        operation: OperationKind::CreateTicket,
        tenant_id: cmd.tenant_id.to_string(),
        factory_id: cmd.factory_id.to_string(),
        ticket_id: None,
        asset_id: Some(cmd.asset_id.to_string()),
        event_type: EventType::Created,
        actor_id: cmd.actor_id.clone(),
        actor_role: cmd.actor_role,
        occurred_at: cmd.occurred_at,
        expected_status: None,
        expected_cycle_no: None,
        reason: None,
        source_submission_id: cmd.source_submission_id.clone(),
        source_form_version: cmd.source_form_version.clone(),
    }
    .digest_hex()
}

fn transition_digest(cmd: &TransitionCommand) -> String {
    DigestInput {
        operation: OperationKind::TransitionTicket,
        tenant_id: cmd.tenant_id.to_string(),
        factory_id: cmd.factory_id.to_string(),
        ticket_id: Some(cmd.ticket_id.to_string()),
        asset_id: None,
        event_type: cmd.event_type,
        actor_id: cmd.actor_id.clone(),
        actor_role: cmd.actor_role,
        occurred_at: cmd.occurred_at,
        expected_status: Some(cmd.expected_status),
        expected_cycle_no: Some(cmd.expected_cycle_no),
        reason: cmd.reason,
        source_submission_id: cmd.source_submission_id.clone(),
        source_form_version: cmd.source_form_version.clone(),
    }
    .digest_hex()
}

fn applied_body(event_id: &str, snapshot: &TicketSnapshot) -> Value {
    json!({
        "event_id": event_id,
        "outcome": "applied",
        "ticket": snapshot
    })
}

fn rejection_details(
    cmd: &TransitionCommand,
    current_status: TicketStatus,
    current_cycle_no: u32,
) -> Value {
    json!({
        "event_id": cmd.event_id,
        "event_type": cmd.event_type.as_str(),
        "actor_role": cmd.actor_role.as_str(),
        "current_status": current_status.as_str(),
        "current_cycle_no": current_cycle_no,
        "expected_status": cmd.expected_status.as_str(),
        "expected_cycle_no": cmd.expected_cycle_no
    })
}

fn parse_status(value: &str) -> Option<TicketStatus> {
    match value {
        "New" => Some(TicketStatus::New),
        "Acknowledged" => Some(TicketStatus::Acknowledged),
        "Resolved" => Some(TicketStatus::Resolved),
        "Verified" => Some(TicketStatus::Verified),
        "Reopened" => Some(TicketStatus::Reopened),
        _ => None,
    }
}

fn rejected_status(error_code: Option<&str>) -> u16 {
    match error_code {
        Some("stale_ticket_state") => 409,
        Some("invalid_transition") => 422,
        Some("role_not_allowed") => 403,
        _ => 500,
    }
}

fn ledger_replay(
    event_id: &str,
    ledger: LedgerRow,
    expected_digest: &str,
) -> Result<CommandResponse, ApiError> {
    if ledger.payload_digest != expected_digest {
        return Err(ApiError::event_id_conflict(event_id));
    }
    match ledger.outcome.as_str() {
        "applied" => Ok(CommandResponse {
            http_status: 200,
            body: ledger.result.0,
            replayed: true,
        }),
        "rejected" => {
            let status = rejected_status(ledger.error_code.as_deref());
            if status == 500 {
                tracing::error!("rejected ledger row has unknown error_code");
                return Err(ApiError::internal_error());
            }
            Ok(CommandResponse {
                http_status: status,
                body: ledger.result.0,
                replayed: true,
            })
        }
        _ => {
            tracing::error!("ledger row has unknown outcome");
            Err(ApiError::internal_error())
        }
    }
}

async fn fetch_ledger(
    conn: &mut PgConnection,
    event_id: &str,
) -> Result<Option<LedgerRow>, sqlx::Error> {
    sqlx::query_as::<_, LedgerRow>(
        "SELECT payload_digest, outcome, error_code, result \
         FROM event_ledger WHERE event_id = $1",
    )
    .bind(event_id)
    .fetch_optional(&mut *conn)
    .await
}

#[allow(clippy::too_many_arguments)]
async fn insert_applied_ledger(
    conn: &mut PgConnection,
    event_id: &str,
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
    cycle_no: i32,
    event_type: &str,
    actor_id: &str,
    actor_role: &str,
    occurred_at: DateTime<Utc>,
    received_at: DateTime<Utc>,
    source_submission_id: Option<&str>,
    source_form_version: Option<&str>,
    reason: Option<&str>,
    digest: &str,
    result_body: &Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO event_ledger \
         (event_id, tenant_id, factory_id, ticket_id, cycle_no, event_type, actor_id, actor_role, \
          occurred_at, received_at, source_submission_id, source_form_version, reason, \
          schema_version, payload_digest, outcome, error_code, result) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, 1, $14, 'applied', NULL, $15)",
    )
    .bind(event_id)
    .bind(tenant_id)
    .bind(factory_id)
    .bind(ticket_id)
    .bind(cycle_no)
    .bind(event_type)
    .bind(actor_id)
    .bind(actor_role)
    .bind(occurred_at)
    .bind(received_at)
    .bind(source_submission_id)
    .bind(source_form_version)
    .bind(reason)
    .bind(digest)
    .bind(Json(result_body))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn insert_rejected_ledger(
    conn: &mut PgConnection,
    cmd: &TransitionCommand,
    cycle_no: i32,
    error_code: &str,
    digest: &str,
    error_body: &Value,
    received_at: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO event_ledger \
         (event_id, tenant_id, factory_id, ticket_id, cycle_no, event_type, actor_id, actor_role, \
          occurred_at, received_at, source_submission_id, source_form_version, reason, \
          schema_version, payload_digest, outcome, error_code, result) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, 1, $14, 'rejected', $15, $16)",
    )
    .bind(&cmd.event_id)
    .bind(cmd.tenant_id)
    .bind(cmd.factory_id)
    .bind(cmd.ticket_id)
    .bind(cycle_no)
    .bind(cmd.event_type.as_str())
    .bind(&cmd.actor_id)
    .bind(cmd.actor_role.as_str())
    .bind(cmd.occurred_at)
    .bind(received_at)
    .bind(cmd.source_submission_id.as_deref())
    .bind(cmd.source_form_version.as_deref())
    .bind(cmd.reason.map(|reason| reason.as_str()))
    .bind(digest)
    .bind(error_code)
    .bind(Json(error_body))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn insert_outbox(
    conn: &mut PgConnection,
    outbox: &OutboxEvent,
    created_at: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO projection_outbox (event_id, payload, created_at) \
         VALUES ($1, $2, $3)",
    )
    .bind(&outbox.event_id)
    .bind(Json(outbox))
    .bind(created_at)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Inserts one notification outbox row inside the ticket transaction. The
/// dedupe key `(event_id, purpose, recipient)` keeps replays and
/// reconciliation scans from creating a second row.
async fn insert_notification_outbox(
    conn: &mut PgConnection,
    event_id: &str,
    purpose: &str,
    recipient: &str,
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
    cycle_no: i32,
    now: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO notification_outbox \
         (outbox_id, event_id, purpose, tenant_id, factory_id, ticket_id, cycle_no, \
          recipient, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9) \
         ON CONFLICT (event_id, purpose, recipient) DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(event_id)
    .bind(purpose)
    .bind(tenant_id)
    .bind(factory_id)
    .bind(ticket_id)
    .bind(cycle_no)
    .bind(recipient)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Resolves the active destinations for one purpose in one factory inside
/// the caller's transaction, so enqueue and configuration are consistent.
async fn active_notification_destinations(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    factory_id: Uuid,
    purpose: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        "SELECT destination FROM notification_recipients \
         WHERE tenant_id = $1 AND factory_id = $2 AND purpose = $3 AND is_active \
         ORDER BY destination ASC",
    )
    .bind(tenant_id)
    .bind(factory_id)
    .bind(purpose)
    .fetch_all(&mut *conn)
    .await
}

/// Enqueues notification rows for one purpose inside the ticket
/// transaction: one row per configured active recipient, or a single
/// empty-recipient row when none are configured (kept visible as
/// unaddressed rather than silently dropping the notification).
async fn enqueue_notifications(
    conn: &mut PgConnection,
    event_id: &str,
    purpose: &str,
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
    cycle_no: i32,
    now: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    let destinations =
        active_notification_destinations(conn, tenant_id, factory_id, purpose).await?;
    if destinations.is_empty() {
        insert_notification_outbox(
            conn, event_id, purpose, "", tenant_id, factory_id, ticket_id, cycle_no, now,
        )
        .await?;
        return Ok(());
    }
    for destination in &destinations {
        insert_notification_outbox(
            conn, event_id, purpose, destination, tenant_id, factory_id, ticket_id, cycle_no, now,
        )
        .await?;
    }
    Ok(())
}

async fn update_cycle_field(
    conn: &mut PgConnection,
    ticket_id: Uuid,
    cycle_no: i32,
    column: &str,
    occurred_at: DateTime<Utc>,
) -> Result<(), ApiError> {
    // `column` is a closed set of internal column names, never user input;
    // each branch keeps a static SQL literal for sqlx's injection audit.
    let query = match column {
        "acknowledged_at" => sqlx::query(
            "UPDATE ticket_cycles SET acknowledged_at = $1 WHERE ticket_id = $2 AND cycle_no = $3",
        ),
        "resolved_at" => sqlx::query(
            "UPDATE ticket_cycles SET resolved_at = $1 WHERE ticket_id = $2 AND cycle_no = $3",
        ),
        "verified_at" => sqlx::query(
            "UPDATE ticket_cycles SET verified_at = $1 WHERE ticket_id = $2 AND cycle_no = $3",
        ),
        _ => {
            tracing::error!("unknown ticket cycle column requested");
            return Err(ApiError::internal_error());
        }
    };
    let result = query
        .bind(occurred_at)
        .bind(ticket_id)
        .bind(cycle_no)
        .execute(&mut *conn)
        .await
        .map_err(|err| map_sqlx_error("update ticket cycle timestamp", err))?;
    if result.rows_affected() != 1 {
        tracing::error!("current ticket cycle row missing when updating {column}");
        return Err(ApiError::internal_error());
    }
    Ok(())
}

async fn load_ticket(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
) -> Result<Option<TicketRow>, sqlx::Error> {
    sqlx::query_as::<_, TicketRow>(
        "SELECT id, tenant_id, factory_id, asset_id, status, cycle_no, version, created_at, updated_at \
         FROM tickets \
         WHERE tenant_id = $1 AND factory_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(factory_id)
    .bind(ticket_id)
    .fetch_optional(&mut *conn)
    .await
}

async fn load_snapshot_by_id(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
) -> Result<Option<TicketSnapshot>, sqlx::Error> {
    let Some(ticket) = load_ticket(&mut *conn, tenant_id, factory_id, ticket_id).await? else {
        return Ok(None);
    };
    let cycles = sqlx::query_as::<_, CycleRow>(
        "SELECT cycle_no, opened_at, acknowledged_at, resolved_at, verified_at, ended_at, ended_reason \
         FROM ticket_cycles \
         WHERE ticket_id = $1 AND tenant_id = $2 AND factory_id = $3 \
         ORDER BY cycle_no ASC",
    )
    .bind(ticket.id)
    .bind(tenant_id)
    .bind(factory_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Some(ticket_snapshot(ticket, cycles)))
}

async fn load_snapshot(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
) -> Result<Option<TicketSnapshot>, sqlx::Error> {
    load_snapshot_by_id(&mut *conn, tenant_id, factory_id, ticket_id).await
}

fn tenant_record(row: TenantRow) -> TenantRecord {
    TenantRecord {
        id: row.id,
        name: row.name,
        created_at: format_ts(row.created_at),
    }
}

fn factory_record(row: FactoryRow) -> FactoryRecord {
    FactoryRecord {
        id: row.id,
        tenant_id: row.tenant_id,
        name: row.name,
        timezone: row.timezone,
        language: row.language,
        currency: row.currency,
        created_at: format_ts(row.created_at),
    }
}

fn asset_record(row: AssetRow) -> AssetRecord {
    AssetRecord {
        id: row.id,
        tenant_id: row.tenant_id,
        factory_id: row.factory_id,
        name: row.name,
        description: row.description,
        line: row.line,
        location: row.location,
        criticality: row.criticality,
        qr_code: row.qr_code,
        created_at: format_ts(row.created_at),
    }
}

fn notification_record(row: NotificationOutboxRow) -> NotificationOutboxRecord {
    NotificationOutboxRecord {
        outbox_id: row.outbox_id.to_string(),
        event_id: row.event_id,
        purpose: row.purpose,
        tenant_id: row.tenant_id.to_string(),
        factory_id: row.factory_id.to_string(),
        ticket_id: row.ticket_id.to_string(),
        cycle_no: row.cycle_no,
        recipient: if row.recipient.is_empty() {
            None
        } else {
            Some(row.recipient)
        },
        state: row.state,
        attempt_count: row.attempt_count,
        next_attempt_at: row.next_attempt_at.map(format_ts),
        last_error: row.last_error,
        created_at: format_ts(row.created_at),
        updated_at: format_ts(row.updated_at),
    }
}

fn notification_recipient_record(row: NotificationRecipientRow) -> NotificationRecipientRecord {
    NotificationRecipientRecord {
        recipient_id: row.recipient_id.to_string(),
        purpose: row.purpose,
        channel: row.channel,
        destination: row.destination,
        display_name: row.display_name,
        is_active: row.is_active,
        created_at: format_ts(row.created_at),
        updated_at: format_ts(row.updated_at),
    }
}

fn escalation_settings_record(row: EscalationSettingsRow) -> EscalationSettingsRecord {
    EscalationSettingsRecord {
        tenant_id: row.tenant_id.to_string(),
        factory_id: row.factory_id.to_string(),
        threshold_minutes: row.threshold_minutes,
        enabled: row.enabled,
        created_at: format_ts(row.created_at),
        updated_at: format_ts(row.updated_at),
    }
}

fn pm_item_record(row: PmItemRow) -> PmItemRecord {
    PmItemRecord {
        id: row.id.to_string(),
        tenant_id: row.tenant_id.to_string(),
        factory_id: row.factory_id.to_string(),
        asset_id: row.asset_id.to_string(),
        description: row.description,
        due_date: row.due_date.format("%Y-%m-%d").to_string(),
        status: row.status,
        completed_on: row.completed_on.map(|date| date.format("%Y-%m-%d").to_string()),
        completed_by: row.completed_by,
        note: row.note,
        created_at: format_ts(row.created_at),
        updated_at: format_ts(row.updated_at),
    }
}

fn owner_summary_schedule_record(row: OwnerSummaryScheduleRow) -> OwnerSummaryScheduleRecord {
    OwnerSummaryScheduleRecord {
        tenant_id: row.tenant_id.to_string(),
        factory_id: row.factory_id.to_string(),
        cadence_days: row.cadence_days,
        lookback_days: row.lookback_days,
        enabled: row.enabled,
        last_generated_at: row.last_generated_at.map(format_ts),
        created_at: format_ts(row.created_at),
        updated_at: format_ts(row.updated_at),
    }
}

fn owner_summary_delivery_record(
    row: OwnerSummaryDeliveryRow,
) -> Result<OwnerSummaryDeliveryRecord, ApiError> {
    let summary: ReportSummaryRecord = serde_json::from_value(row.summary.0).map_err(|err| {
        tracing::error!(error = %err, "stored owner-summary delivery payload is invalid");
        ApiError::internal_error()
    })?;
    Ok(OwnerSummaryDeliveryRecord {
        delivery_id: row.delivery_id.to_string(),
        tenant_id: row.tenant_id.to_string(),
        factory_id: row.factory_id.to_string(),
        generated_at: format_ts(row.generated_at),
        as_of: format_ts(row.as_of),
        window_from: format_ts(row.window_from),
        lookback_days: row.lookback_days as u32,
        summary,
    })
}

fn holiday_record(row: HolidayRow) -> HolidayRecord {
    HolidayRecord {
        holiday_date: row.holiday_date.format("%Y-%m-%d").to_string(),
        note: row.note,
        created_at: format_ts(row.created_at),
    }
}

fn claimed_notification_record(row: ClaimedNotificationRow) -> ClaimedNotificationRecord {
    ClaimedNotificationRecord {
        outbox_id: row.outbox_id.to_string(),
        event_id: row.event_id,
        purpose: row.purpose,
        tenant_id: row.tenant_id.to_string(),
        factory_id: row.factory_id.to_string(),
        ticket_id: row.ticket_id.to_string(),
        asset_id: row.asset_id.to_string(),
        cycle_no: row.cycle_no,
        recipient: row.recipient,
        state: row.state,
        attempt_count: row.attempt_count,
        next_attempt_at: format_ts(row.next_attempt_at.expect("claimed rows carry a lease deadline")),
        last_error: row.last_error,
        created_at: format_ts(row.created_at),
        updated_at: format_ts(row.updated_at),
    }
}

fn ticket_summary(ticket: &TicketRow) -> TicketSummary {
    TicketSummary {
        id: ticket.id.to_string(),
        tenant_id: ticket.tenant_id.to_string(),
        factory_id: ticket.factory_id.to_string(),
        asset_id: ticket.asset_id.to_string(),
        status: ticket.status.clone(),
        cycle_no: ticket.cycle_no,
        version: ticket.version,
        created_at: format_ts(ticket.created_at),
        updated_at: format_ts(ticket.updated_at),
    }
}

fn ticket_snapshot(ticket: TicketRow, cycles: Vec<CycleRow>) -> TicketSnapshot {
    TicketSnapshot {
        id: ticket.id.to_string(),
        tenant_id: ticket.tenant_id.to_string(),
        factory_id: ticket.factory_id.to_string(),
        asset_id: ticket.asset_id.to_string(),
        status: ticket.status,
        cycle_no: ticket.cycle_no,
        version: ticket.version,
        created_at: format_ts(ticket.created_at),
        updated_at: format_ts(ticket.updated_at),
        cycles: cycles
            .into_iter()
            .map(|cycle| CycleSnapshot {
                cycle_no: cycle.cycle_no,
                opened_at: format_ts(cycle.opened_at),
                acknowledged_at: cycle.acknowledged_at.map(format_ts),
                resolved_at: cycle.resolved_at.map(format_ts),
                verified_at: cycle.verified_at.map(format_ts),
                ended_at: cycle.ended_at.map(format_ts),
                ended_reason: cycle.ended_reason,
            })
            .collect(),
    }
}
