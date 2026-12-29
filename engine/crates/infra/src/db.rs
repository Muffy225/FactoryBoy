//! PostgreSQL pool setup, embedded migrations, and health probes.

use std::time::Duration;

use sqlx::migrate::Migrator;
use sqlx::postgres::{PgPool, PgPoolOptions};

/// Embedded migrations from `engine/migrations`.
static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// Session advisory lock key held while applying migrations.
pub const MIGRATION_LOCK_ID: i64 = 2026122901;

/// Connects to PostgreSQL with bounded pool acquisition timeouts.
pub async fn connect(database_url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(16)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await
}

/// Acquires a dedicated connection, takes the advisory lock, and runs the
/// embedded migrations. The lock is always released, even if migration fails.
pub async fn run_migrations(pool: &PgPool) -> Result<(), String> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|err| format!("failed to acquire connection for migrations: {err}"))?;

    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_LOCK_ID)
        .execute(&mut *conn)
        .await
        .map_err(|err| format!("failed to acquire migration advisory lock: {err}"))?;

    let migration_result = MIGRATOR.run(&mut *conn).await;

    let unlock_result = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(MIGRATION_LOCK_ID)
        .execute(&mut *conn)
        .await;
    if let Err(err) = unlock_result {
        tracing::warn!(error = %err, "failed to release migration advisory lock");
    }

    match migration_result {
        Ok(()) => Ok(()),
        Err(err) => Err(format!("database migration failed: {err}")),
    }
}

/// 1-second PostgreSQL readiness probe.
pub async fn ping(pool: &PgPool) -> bool {
    let fut = sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(pool);
    matches!(
        tokio::time::timeout(Duration::from_secs(1), fut).await,
        Ok(Ok(1))
    )
}
