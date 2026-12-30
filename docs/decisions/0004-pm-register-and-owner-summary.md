# ADR 0004: PM Register and Owner-Summary Delivery — Engine-Owned for the Pilot

- **Status:** Accepted for the pilot local build (2026-12-30, under the owner's build-task instruction to complete the B-track backend subtasks); production cutover ownership and outbound delivery remain To verify
- **Date:** 2026-12-30
- **Deciders:** FactoryBoy founder/product owner (task instruction); recorded by the build
- **Related:** [ADR 0002](0002-engine-service.md), [ADR 0003](0003-pilot-decisions.md), [Architecture](../architecture.md), [MVP scope](../mvp-scope.md), [Glossary](../../README.md#glossary)

## Context

[ADR 0002](0002-engine-service.md) assigns the PM register, report definitions, and non-engine configuration to Baserow, and [ADR 0003](0003-pilot-decisions.md) decision 2 kept that assignment while moving only notification/escalation configuration into PostgreSQL for the pilot. However, [mvp-scope.md](../mvp-scope.md) requires two pilot capabilities the engine read model must serve:

- **Basic PM register:** asset-linked checklist items with due date, completion status/date/by, and overdue views (no automatic recurrence engine).
- **Short owner summary:** open tickets, ageing, repeat breakdowns, PM overdue/completion, and delivery/escalation failures, at an agreed cadence.

Baserow is not yet integrated, the engine's owner-summary metrics read already computes the ticket portion from PostgreSQL, and the remaining B-track backend subtasks are the PM register and assembled owner-summary delivery. Blocking those on a Baserow integration would leave the pilot's core reporting loop unbuilt and untested.

## Decision

For the **pilot only**, the engine owns:

1. **PM register in PostgreSQL** (`pm_items`): manually scheduled checklist items linked to an asset in the same factory, with description, due date, status (`not_done`/`done`), completion date/by, and optional note. No recurrence, work orders, scheduling rules, or compliance certification; those remain out of scope ([mvp-scope.md](../mvp-scope.md) Won't list). Writes are platform-admin only in the local prototype; reads require a factory membership or platform admin, matching existing scoped reads. "Today" for overdue evaluation is computed in the factory timezone.
2. **Owner-summary cadence configuration in PostgreSQL** (`owner_summary_schedules`): per-factory cadence in days (1–90), lookback window in days (1–3650), and an enable flag, managed by admin API with scoped reads.
3. **Assembled owner-summary delivery snapshots** (`owner_summary_deliveries`): a background worker inside the Rust API (single-instance pilot assumption, like [ADR 0003](0003-pilot-decisions.md) decision 3) checks enabled schedules whose cadence has elapsed, computes the full summary fresh in PostgreSQL (ticket metrics plus PM overdue/completion and delivery/escalation failure/recovery counts), and persists an immutable JSON snapshot together with the next due state in one transaction. The schedule row is locked and re-checked under the lock so repeated polls cannot generate a second delivery for the same period.

"Delivery" in this pilot means the durable assembled snapshot stored by the engine and readable through the API. The outbound channel (WhatsApp message, email, PDF/CSV export) is **not built** and remains **To verify**; until it is decided and built, delivery to the owner is a manual read/export step.

This supersedes ADR 0002's Baserow assignment **only** for the PM register and owner-summary schedule/delivery data, and only for the pilot. Baserow remains the intended operational UI and may take over the PM register after the pilot; that would require a new decision with a migration path. Report definitions, other non-engine configuration, and operational user management stay with Baserow as before (not built).

## Implemented and verified locally (2026-12-30)

Migration `202612300006_pm_and_owner_summary.sql` adds `pm_items` (asset composite FK, status/completion consistency CHECK, due-date and scope indexes), `owner_summary_schedules` (per-factory PK, range CHECKs, due partial index), and `owner_summary_deliveries` (immutable snapshot with `summary jsonb` and scope index). The API adds:

- `POST .../pm-items` (admin; `asset_id`, `description`, `due_date`, optional `note`),
- `GET .../pm-items` (scope reader; filters `status` = `not_done`/`done`/`overdue`, `asset_id`, keyset `limit`/`cursor`),
- `POST .../pm-items/{pm_item_id}/complete` (admin; `completed_on`, `completed_by`, optional replacement `note`; `409 pm_item_conflict` when already complete),
- `GET .../reports/summary` extended with `pm_overdue {count, oldest_days_overdue}`, `pm_completion {due_count, completed_count, on_time_completed_count, completion_rate, on_time_rate}`, `delivery {failed_permanent, retrying, blocked, unaddressed, recovered}`, and `escalations {fired, failed_permanent, recovered}`,
- `GET/PUT .../reports/summary/schedule` (scoped read / admin upsert; `404` until configured; upsert preserves `last_generated_at`),
- `GET .../reports/summary/deliveries` (scope reader; newest first, keyset paginated).

The worker (`engine/crates/infra/src/owner_summary.rs`, `FB_SUMMARY_POLL_MS`, default 60000 ms, 500 ms in Compose) runs alongside the escalation scheduler. Verification is recorded in the root README's [Local verification record](../../README.md#local-verification-record-2026-12-29); e2e section 21 covers the PM register and cadence delivery end to end.

## Consequences

- The engine's API surface and PostgreSQL schema grow by three tables and six endpoints; they carry the same strict validation, scoping, and e2e coverage as existing endpoints.
- PM metrics are computed from engine data; if Baserow later takes over the PM register, the summary read model must be re-pointed or the register migrated — a new decision, not automatic.
- Owner-summary delivery depends on the API process for time-based behaviour (same single-instance pilot assumption as the escalation scheduler). Multi-instance coordination remains out of pilot scope.
- "Delivered" in pilot reporting means the snapshot exists in the engine; owner receipt is not confirmed. Do not claim the owner was notified until the outbound channel exists and is verified.
- ADR 0002 and ADR 0003 remain authoritative except for this pilot ownership change; the Baserow ownership row in ADR 0002's architecture matrix is read as amended by this ADR for the PM register and owner-summary schedule/delivery data for the pilot only.

## Validation items

- PM register API, owner-summary metrics extension, schedule configuration, and cadence-generated delivery snapshots: **Verified locally (2026-12-30)** in the root README's [Local verification record](../../README.md#local-verification-record-2026-12-29).
- Outbound owner-summary channel (WhatsApp/email/export) and owner receipt: **To verify** / not built.
- Post-pilot Baserow ownership and migration of the PM register and summary configuration: **To verify** if pursued.
- Real deployment clock/timezone operations and multi-instance coordination: **To verify**.
