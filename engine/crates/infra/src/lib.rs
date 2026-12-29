#![forbid(unsafe_code)]
//! FactoryBoy engine infrastructure: PostgreSQL transactions, Redis adapters,
//! and the MongoDB timeline projection.

mod db;
pub mod error;
pub mod models;
mod mongo_store;
mod projection;
mod redis_store;
mod store;
mod timefmt;

pub use db::{connect as connect_postgres, run_migrations};
pub use error::{is_unique_violation, map_sqlx_error, ApiError};
pub use models::{
    AssetRecord, CommandResponse, CreateAssetCommand, CreateFactoryCommand, CreateTenantCommand,
    CreateTicketCommand, CycleSnapshot, FactoryRecord, OutboxEvent, TenantRecord, TicketSnapshot,
    TimelineEvent, TimelineResponse, TransitionCommand,
};
pub use mongo_store::MongoStore;
pub use projection::{project_pending, run_projection_worker};
pub use redis_store::{CachedEventResult, RateLimitDecision, RedisStore};
pub use store::{ComponentHealth, EngineStore};
pub use timefmt::{format_ts, parse_ts};
