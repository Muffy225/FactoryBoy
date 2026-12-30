//! Engine-internal escalation scheduler worker (ADR 0003 decision 3).
//!
//! Assumes the single-instance pilot deployment: one API process evaluates
//! the single escalation rule periodically. Correctness does not depend on
//! that assumption alone: every ticket/cycle firing is recorded in
//! `escalation_firings` with a `(ticket_id, cycle_no)` unique key, and the
//! firing insert plus its notification outbox rows commit in one
//! transaction, so repeated evaluations (or a second process) cannot enqueue
//! a second escalation for the same cycle.
//!
//! Evaluation semantics:
//! - Only current cycles of tickets in `New` or `Reopened` with an
//!   unacknowledged, not-yet-ended current cycle are candidates.
//! - The factory must have escalation settings configured, enabled, and a
//!   valid IANA timezone, plus configured business hours.
//! - "Now" must fall inside a local business-hour window on a non-holiday
//!   factory-local day.
//! - The threshold is measured in business minutes: the sum of overlaps
//!   between the cycle's open interval and the factory's business-hour
//!   windows, excluding holiday local dates.
//! - One escalation notification is enqueued per configured active
//!   `escalation` recipient, or one empty-recipient row when none is
//!   configured (kept visible as unaddressed, never claimable).

use std::time::Duration;

use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

const ESCALATION_PURPOSE: &str = "escalation";

#[derive(Debug, Clone, FromRow)]
struct EscalationCandidate {
    tenant_id: Uuid,
    factory_id: Uuid,
    ticket_id: Uuid,
    cycle_no: i32,
}

#[derive(Debug, Clone, FromRow)]
struct TicketCycleState {
    status: String,
    cycle_no: i32,
    acknowledged_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
}

/// Evaluates the escalation rule once and enqueues due escalations. Returns
/// the number of ticket cycles that fired in this pass.
pub async fn evaluate_escalations(pool: &PgPool, now: DateTime<Utc>) -> Result<usize, String> {
    let candidates = sqlx::query_as::<_, EscalationCandidate>(
        "WITH localized AS ( \
             SELECT t.tenant_id, t.factory_id, t.id AS ticket_id, t.cycle_no, \
                    tc.opened_at, e.threshold_minutes, \
                    ($1::timestamptz AT TIME ZONE f.timezone) AS local_now, \
                    (tc.opened_at AT TIME ZONE f.timezone) AS local_opened \
             FROM tickets t \
             JOIN ticket_cycles tc \
               ON tc.ticket_id = t.id AND tc.cycle_no = t.cycle_no \
             JOIN escalation_settings e \
               ON e.tenant_id = t.tenant_id AND e.factory_id = t.factory_id \
             JOIN factories f \
               ON f.tenant_id = t.tenant_id AND f.id = t.factory_id \
             JOIN pg_timezone_names tz \
               ON tz.name = f.timezone \
             WHERE e.enabled \
               AND t.status IN ('New', 'Reopened') \
               AND tc.acknowledged_at IS NULL \
               AND tc.ended_at IS NULL \
               AND NOT EXISTS ( \
                   SELECT 1 FROM escalation_firings ef \
                   WHERE ef.ticket_id = t.id AND ef.cycle_no = t.cycle_no \
               ) \
         ), current_open AS ( \
             SELECT l.* \
             FROM localized l \
             WHERE NOT EXISTS ( \
                 SELECT 1 FROM factory_holidays h \
                 WHERE h.tenant_id = l.tenant_id AND h.factory_id = l.factory_id \
                   AND h.holiday_date = l.local_now::date \
             ) \
             AND EXISTS ( \
                 SELECT 1 FROM business_hours bh \
                 WHERE bh.tenant_id = l.tenant_id AND bh.factory_id = l.factory_id \
                   AND bh.day_of_week = EXTRACT(ISODOW FROM l.local_now)::smallint \
                   AND ((EXTRACT(HOUR FROM l.local_now) * 60 \
                         + EXTRACT(MINUTE FROM l.local_now) \
                         + EXTRACT(SECOND FROM l.local_now) / 60.0) >= bh.start_minute) \
                   AND ((EXTRACT(HOUR FROM l.local_now) * 60 \
                         + EXTRACT(MINUTE FROM l.local_now) \
                         + EXTRACT(SECOND FROM l.local_now) / 60.0) < bh.end_minute) \
             ) \
         ), business_minutes AS ( \
             SELECT o.tenant_id, o.factory_id, o.ticket_id, o.cycle_no, o.threshold_minutes, \
                    COALESCE(SUM( \
                        CASE WHEN w.w_end IS NULL THEN 0 \
                             WHEN w.w_end > o.local_opened AND w.w_start < o.local_now \
                             THEN EXTRACT(EPOCH FROM ( \
                                 LEAST(w.w_end, o.local_now) \
                                 - GREATEST(w.w_start, o.local_opened) \
                             )) / 60.0 \
                             ELSE 0 END \
                    ), 0) AS elapsed_minutes \
             FROM current_open o \
             CROSS JOIN LATERAL generate_series( \
                 o.local_opened::date::timestamp, \
                 o.local_now::date::timestamp, \
                 INTERVAL '1 day' \
             ) AS d(day) \
             LEFT JOIN LATERAL ( \
                 SELECT d.day + (bh.start_minute * INTERVAL '1 minute') AS w_start, \
                        d.day + (bh.end_minute * INTERVAL '1 minute') AS w_end \
                 FROM business_hours bh \
                 WHERE bh.tenant_id = o.tenant_id AND bh.factory_id = o.factory_id \
                   AND bh.day_of_week = EXTRACT(ISODOW FROM d.day)::smallint \
                   AND NOT EXISTS ( \
                       SELECT 1 FROM factory_holidays h \
                       WHERE h.tenant_id = o.tenant_id AND h.factory_id = o.factory_id \
                         AND h.holiday_date = d.day::date \
                   ) \
             ) w ON true \
             GROUP BY o.tenant_id, o.factory_id, o.ticket_id, o.cycle_no, o.threshold_minutes \
         ) \
         SELECT tenant_id, factory_id, ticket_id, cycle_no \
         FROM business_minutes \
         WHERE elapsed_minutes >= threshold_minutes \
         ORDER BY tenant_id, factory_id, ticket_id, cycle_no",
    )
    .bind(now)
    .fetch_all(pool)
    .await
    .map_err(|err| format!("escalation candidate query failed: {err}"))?;

    let mut fired = 0usize;
    for candidate in candidates {
        match fire_candidate(pool, &candidate, now).await? {
            true => fired += 1,
            false => {}
        }
    }
    Ok(fired)
}

async fn fire_candidate(
    pool: &PgPool,
    candidate: &EscalationCandidate,
    now: DateTime<Utc>,
) -> Result<bool, String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| format!("escalation begin failed: {err}"))?;

    // Re-check the current cycle under lock so an acknowledgement or cycle
    // change that committed after the candidate query cannot be escalated.
    let state = sqlx::query_as::<_, TicketCycleState>(
        "SELECT t.status, t.cycle_no, tc.acknowledged_at, tc.ended_at \
         FROM tickets t \
         JOIN ticket_cycles tc \
           ON tc.ticket_id = t.id AND tc.cycle_no = $4 \
         WHERE t.tenant_id = $1 AND t.factory_id = $2 AND t.id = $3 \
         FOR UPDATE OF t, tc",
    )
    .bind(candidate.tenant_id)
    .bind(candidate.factory_id)
    .bind(candidate.ticket_id)
    .bind(candidate.cycle_no)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|err| format!("escalation lock cycle failed: {err}"))?;

    let Some(state) = state else {
        let _ = tx.rollback().await;
        return Ok(false);
    };
    let still_due = state.cycle_no == candidate.cycle_no
        && (state.status == "New" || state.status == "Reopened")
        && state.acknowledged_at.is_none()
        && state.ended_at.is_none();
    if !still_due {
        let _ = tx.rollback().await;
        return Ok(false);
    }

    let escalation_event_id = Uuid::new_v4();
    let inserted = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO escalation_firings \
         (escalation_event_id, tenant_id, factory_id, ticket_id, cycle_no, fired_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (ticket_id, cycle_no) DO NOTHING \
         RETURNING escalation_event_id",
    )
    .bind(escalation_event_id)
    .bind(candidate.tenant_id)
    .bind(candidate.factory_id)
    .bind(candidate.ticket_id)
    .bind(candidate.cycle_no)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|err| format!("escalation firing insert failed: {err}"))?;
    let Some(escalation_event_id) = inserted else {
        let _ = tx.rollback().await;
        return Ok(false);
    };

    let destinations = sqlx::query_scalar::<_, String>(
        "SELECT destination FROM notification_recipients \
         WHERE tenant_id = $1 AND factory_id = $2 AND purpose = $3 AND is_active \
         ORDER BY destination ASC",
    )
    .bind(candidate.tenant_id)
    .bind(candidate.factory_id)
    .bind(ESCALATION_PURPOSE)
    .fetch_all(&mut *tx)
    .await
    .map_err(|err| format!("escalation recipient query failed: {err}"))?;

    if destinations.is_empty() {
        insert_escalation_outbox(
            &mut tx,
            escalation_event_id,
            candidate,
            "",
            now,
        )
        .await?;
    } else {
        for destination in &destinations {
            insert_escalation_outbox(
                &mut tx,
                escalation_event_id,
                candidate,
                destination,
                now,
            )
            .await?;
        }
    }

    tx.commit()
        .await
        .map_err(|err| format!("escalation commit failed: {err}"))?;
    Ok(true)
}

async fn insert_escalation_outbox(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    escalation_event_id: Uuid,
    candidate: &EscalationCandidate,
    recipient: &str,
    now: DateTime<Utc>,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO notification_outbox \
         (outbox_id, event_id, escalation_event_id, purpose, tenant_id, factory_id, \
          ticket_id, cycle_no, recipient, created_at, updated_at) \
         VALUES ($1, NULL, $2, $3, $4, $5, $6, $7, $8, $9, $9) \
         ON CONFLICT DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(escalation_event_id)
    .bind(ESCALATION_PURPOSE)
    .bind(candidate.tenant_id)
    .bind(candidate.factory_id)
    .bind(candidate.ticket_id)
    .bind(candidate.cycle_no)
    .bind(recipient)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(|err| format!("escalation outbox insert failed: {err}"))?;
    Ok(())
}

/// Runs until cancelled: evaluates the escalation rule every `poll_ms`
/// milliseconds.
pub async fn run_escalation_worker(pool: PgPool, poll_ms: u64) {
    let poll_interval = Duration::from_millis(poll_ms.max(10));
    let mut degraded = false;
    loop {
        match evaluate_escalations(&pool, Utc::now()).await {
            Ok(count) => {
                if degraded {
                    tracing::info!("escalation scheduler recovered");
                    degraded = false;
                }
                if count > 0 {
                    tracing::info!(count, "escalation notifications enqueued");
                }
            }
            Err(err) => {
                if !degraded {
                    tracing::warn!(error = %err, "escalation evaluation failed; will retry");
                    degraded = true;
                }
            }
        }
        tokio::time::sleep(poll_interval).await;
    }
}
