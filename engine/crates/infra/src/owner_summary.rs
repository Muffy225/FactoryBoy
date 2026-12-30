//! Owner-summary cadence worker (ADR 0004, pilot local slice).
//!
//! Assumes the single-instance pilot deployment. Every pass selects enabled
//! schedules whose cadence has elapsed, computes the assembled summary fresh
//! in PostgreSQL, and persists an immutable snapshot in
//! owner_summary_deliveries in a transaction that also advances
//! last_generated_at. The schedule row is locked and re-checked under the
//! lock, so repeated evaluation cannot generate a second delivery for the
//! same due period. Outbound delivery (message/export) is not built; the
//! persisted snapshot is the pilot's delivered owner summary.

use std::time::Duration;

use chrono::{DateTime, Utc};
use sqlx::types::Json;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::models::ReportSummaryQuery;
use crate::store::compute_report_summary;

#[derive(Debug, Clone, FromRow)]
struct DueSchedule {
    tenant_id: Uuid,
    factory_id: Uuid,
    lookback_days: i32,
}

/// Evaluates due owner-summary schedules once and persists one delivery per
/// schedule that is still due under lock. Returns the number generated.
pub async fn evaluate_owner_summary_deliveries(
    pool: &PgPool,
    now: DateTime<Utc>,
) -> Result<usize, String> {
    // Align the point-in-time with PostgreSQL timestamptz precision
    // (microseconds) so the stored snapshot and a fresh read for the same
    // as_of format identically.
    let now = DateTime::<Utc>::from_timestamp_micros(now.timestamp_micros()).unwrap_or(now);
    let due = sqlx::query_as::<_, DueSchedule>(
        "SELECT tenant_id, factory_id, lookback_days \
         FROM owner_summary_schedules \
         WHERE enabled \
           AND (last_generated_at IS NULL \
                OR last_generated_at + make_interval(days => cadence_days) <= $1) \
         ORDER BY tenant_id ASC, factory_id ASC",
    )
    .bind(now)
    .fetch_all(pool)
    .await
    .map_err(|err| format!("owner-summary due query failed: {err}"))?;

    let mut generated = 0usize;
    for schedule in due {
        let query = ReportSummaryQuery {
            tenant_id: schedule.tenant_id,
            factory_id: schedule.factory_id,
            as_of: now,
            lookback_days: schedule.lookback_days.max(1) as u32,
        };
        let summary = compute_report_summary(pool, &query)
            .await
            .map_err(|err| format!("owner-summary compute failed: {err}"))?;
        let summary_json = serde_json::to_value(&summary)
            .map_err(|err| format!("owner-summary serialization failed: {err}"))?;

        let mut tx = pool
            .begin()
            .await
            .map_err(|err| format!("owner-summary begin failed: {err}"))?;
        let still_due = sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM owner_summary_schedules \
             WHERE tenant_id = $1 AND factory_id = $2 AND enabled \
               AND (last_generated_at IS NULL \
                    OR last_generated_at + make_interval(days => cadence_days) <= $3) \
             FOR UPDATE",
        )
        .bind(schedule.tenant_id)
        .bind(schedule.factory_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| format!("owner-summary lock schedule failed: {err}"))?;
        if still_due.is_none() {
            let _ = tx.rollback().await;
            continue;
        }

        let window_from = now - chrono::Duration::days(i64::from(query.lookback_days));
        sqlx::query(
            "INSERT INTO owner_summary_deliveries \
             (delivery_id, tenant_id, factory_id, generated_at, as_of, window_from, \
              lookback_days, summary) \
             VALUES ($1, $2, $3, $4, $4, $5, $6, $7)",
        )
        .bind(Uuid::new_v4())
        .bind(schedule.tenant_id)
        .bind(schedule.factory_id)
        .bind(now)
        .bind(window_from)
        .bind(query.lookback_days as i32)
        .bind(Json(summary_json))
        .execute(&mut *tx)
        .await
        .map_err(|err| format!("owner-summary delivery insert failed: {err}"))?;

        sqlx::query(
            "UPDATE owner_summary_schedules \
             SET last_generated_at = $3, updated_at = $3 \
             WHERE tenant_id = $1 AND factory_id = $2",
        )
        .bind(schedule.tenant_id)
        .bind(schedule.factory_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| format!("owner-summary schedule update failed: {err}"))?;

        tx.commit()
            .await
            .map_err(|err| format!("owner-summary commit failed: {err}"))?;
        generated += 1;
    }
    Ok(generated)
}

/// Runs until cancelled: evaluates due schedules every `poll_ms` milliseconds.
pub async fn run_owner_summary_worker(pool: PgPool, poll_ms: u64) {
    let poll_interval = Duration::from_millis(poll_ms.max(10));
    let mut degraded = false;
    loop {
        match evaluate_owner_summary_deliveries(&pool, Utc::now()).await {
            Ok(count) => {
                if degraded {
                    tracing::info!("owner-summary scheduler recovered");
                    degraded = false;
                }
                if count > 0 {
                    tracing::info!(count, "owner-summary deliveries generated");
                }
            }
            Err(err) => {
                if !degraded {
                    tracing::warn!(error = %err, "owner-summary evaluation failed; will retry");
                    degraded = true;
                }
            }
        }
        tokio::time::sleep(poll_interval).await;
    }
}
