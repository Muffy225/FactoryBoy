#![forbid(unsafe_code)]
//! FactoryBoy engine infrastructure: PostgreSQL transactions, Redis adapters,
//! and the MongoDB timeline projection.

mod auth_store;
mod db;
pub mod error;
mod escalation;
pub mod models;
mod mongo_store;
mod owner_summary;
mod projection;
mod redis_store;
mod store;
mod timefmt;

pub use auth_store::{
    actor_factory_roles, actor_memberships, assign_membership, authenticate_bearer_token,
    bootstrap_admin, constant_time_eq, create_actor, generate_token, hash_token,
    factory_exists, is_ingest_service_actor, remove_membership, revoke_actor_tokens,
    rotate_actor_token, set_ingest_service_actor, ActorRecord, ActorTokenRecord,
    AuthenticatedActor, MembershipRecord,
};
pub use db::{connect as connect_postgres, run_migrations};
pub use error::{
    is_unique_violation, map_sqlx_error, unique_violation_constraint, ApiError,
};
pub use models::{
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
    TicketListPage, TicketSnapshot, TicketSummary, TimelineEvent, TimelineResponse,
    TransitionCommand, UpsertEscalationSettingsCommand, UpsertOwnerSummaryScheduleCommand,
};
pub use escalation::{evaluate_escalations, run_escalation_worker};
pub use owner_summary::{evaluate_owner_summary_deliveries, run_owner_summary_worker};
pub use mongo_store::MongoStore;
pub use projection::{project_pending, run_projection_worker};
pub use redis_store::{CachedEventResult, RateLimitDecision, RedisStore};
pub use store::{
    ComponentHealth, EngineStore, MAX_DISPATCH_ATTEMPTS, RETRY_BACKOFF_SECONDS,
};
pub use timefmt::{format_ts, parse_ts};
