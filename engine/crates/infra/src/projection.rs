//! Transactional outbox projection worker: PostgreSQL -> MongoDB timeline.
//!
//! Each pending row is claimed and committed independently with
//! `FOR UPDATE SKIP LOCKED`, so one failing or malformed row cannot block the
//! rest of the batch. MongoDB writes use idempotent `$setOnInsert` upserts
//! keyed by `_id = event_id`, so retries after partial failure cannot
//! duplicate timeline events.

use std::time::Duration;

use serde_json::Value;
use sqlx::types::Json;
use sqlx::{FromRow, PgPool};

use crate::models::OutboxEvent;
use crate::mongo_store::MongoStore;

const PROJECTION_BATCH_LIMIT: i64 = 50;
const MAX_ERROR_CHARS: usize = 300;

#[derive(Debug, FromRow)]
struct PendingRow {
    event_id: String,
}

#[derive(Debug, FromRow)]
struct ClaimedRow {
    payload: Json<Value>,
}

/// Projects one batch of pending outbox rows.
///
/// Rows with no prior failures are tried first (lowest `attempts`), then
/// older rows, so a repeatedly failing row cannot starve fresh or less-failed
/// rows. Successful rows are marked processed in their own committed
/// transaction. Failed rows keep `processed_at = NULL`, increment `attempts`,
/// and store a short sanitized error category in `last_error` in a separate
/// committed update.
pub async fn project_pending(pool: &PgPool, mongo: &MongoStore) -> Result<usize, String> {
    let candidates = sqlx::query_as::<_, PendingRow>(
        "SELECT event_id FROM projection_outbox \
         WHERE processed_at IS NULL \
         ORDER BY attempts ASC, created_at ASC, event_id ASC \
         LIMIT $1",
    )
    .bind(PROJECTION_BATCH_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(|err| format!("projection candidate query failed: {err}"))?;

    let mut processed = 0usize;
    for candidate in candidates {
        if process_row(pool, mongo, &candidate.event_id).await? {
            processed += 1;
        }
    }
    Ok(processed)
}

async fn process_row(pool: &PgPool, mongo: &MongoStore, event_id: &str) -> Result<bool, String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| format!("projection begin failed: {err}"))?;

    let row = sqlx::query_as::<_, ClaimedRow>(
        "SELECT payload FROM projection_outbox \
         WHERE event_id = $1 AND processed_at IS NULL \
         FOR UPDATE SKIP LOCKED",
    )
    .bind(event_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|err| format!("projection claim failed: {err}"))?;

    let Some(row) = row else {
        let _ = tx.rollback().await;
        return Ok(false);
    };

    let outcome = match serde_json::from_value::<OutboxEvent>(row.payload.0) {
        Ok(event) => mongo.upsert_timeline_event(&event).await,
        Err(_) => Err("invalid_payload".to_string()),
    };

    match outcome {
        Ok(()) => {
            sqlx::query(
                "UPDATE projection_outbox \
                 SET processed_at = now(), last_error = NULL \
                 WHERE event_id = $1",
            )
            .bind(event_id)
            .execute(&mut *tx)
            .await
            .map_err(|err| format!("projection mark processed failed: {err}"))?;

            tx.commit()
                .await
                .map_err(|err| format!("projection commit failed: {err}"))?;
            Ok(true)
        }
        Err(err) => {
            let category = sanitize_projection_error(&err);
            if let Err(rollback_err) = tx.rollback().await {
                tracing::warn!(
                    error = %rollback_err,
                    "projection row rollback failed while releasing lock"
                );
            }
            tracing::warn!(
                event_id = %event_id,
                error = %err,
                category = %category,
                "projection row failed; will retry"
            );

            sqlx::query(
                "UPDATE projection_outbox \
                 SET attempts = attempts + 1, last_error = $2 \
                 WHERE event_id = $1 AND processed_at IS NULL",
            )
            .bind(event_id)
            .bind(&category)
            .execute(pool)
            .await
            .map_err(|err| format!("projection failure update failed: {err}"))?;
            Ok(false)
        }
    }
}

/// Maps an internal projection error to a short, static category safe to
/// persist: no connection strings, driver details, or payload contents.
fn sanitize_projection_error(err: &str) -> String {
    let category = if err == "invalid_payload" {
        "invalid_payload"
    } else if err.starts_with("invalid occurred_at") {
        "invalid_payload:occurred_at"
    } else if err.starts_with("invalid recorded_at") {
        "invalid_payload:recorded_at"
    } else if err.starts_with("mongo upsert failed") {
        "mongo_upsert_failed"
    } else {
        "projection_failed"
    };
    category.chars().take(MAX_ERROR_CHARS).collect()
}

/// Runs until cancelled: ensures the timeline index best-effort, then
/// projects pending outbox rows every `poll_ms` milliseconds.
pub async fn run_projection_worker(pool: PgPool, mongo: MongoStore, poll_ms: u64) {
    let poll_interval = Duration::from_millis(poll_ms.max(10));
    let mut index_ready = false;
    let mut degraded = false;

    loop {
        if !index_ready {
            match mongo.ensure_index().await {
                Ok(()) => {
                    index_ready = true;
                    tracing::info!("mongo timeline index ready");
                }
                Err(err) => {
                    if !degraded {
                        tracing::warn!(error = %err, "mongo timeline index not ready; will retry");
                        degraded = true;
                    }
                    tokio::time::sleep(poll_interval).await;
                    continue;
                }
            }
        }

        match project_pending(&pool, &mongo).await {
            Ok(count) => {
                if degraded {
                    tracing::info!("mongo projection recovered");
                    degraded = false;
                }
                if count > 0 {
                    tracing::debug!(count, "projected ticket events to mongo");
                }
            }
            Err(err) => {
                if !degraded {
                    tracing::warn!(error = %err, "mongo projection failed; will retry");
                    degraded = true;
                }
            }
        }

        tokio::time::sleep(poll_interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::sanitize_projection_error;

    #[test]
    fn error_categories_are_short_and_sanitized() {
        assert_eq!(sanitize_projection_error("invalid_payload"), "invalid_payload");
        assert_eq!(
            sanitize_projection_error("invalid occurred_at in outbox payload"),
            "invalid_payload:occurred_at"
        );
        assert_eq!(
            sanitize_projection_error("invalid recorded_at in outbox payload"),
            "invalid_payload:recorded_at"
        );
        assert_eq!(
            sanitize_projection_error(
                "mongo upsert failed: mongodb://user:secret@example.invalid/db"
            ),
            "mongo_upsert_failed"
        );
        assert_eq!(
            sanitize_projection_error("unexpected driver detail"),
            "projection_failed"
        );
        assert!(sanitize_projection_error(&"x".repeat(1000)).len() <= 300);
    }
}
