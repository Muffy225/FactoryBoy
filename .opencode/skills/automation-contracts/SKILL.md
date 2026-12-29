---
name: automation-contracts
description: Use when designing or reviewing FactoryBoy event envelopes, deduplication, the event ledger, outbox retries, the escalation rule, or replay and duplicate tests.
---

# Automation Contracts

Use this skill when designing or reviewing FactoryBoy's event envelope, deduplication, event ledger, notification outbox, escalation rule, or replay and duplicate tests across the Rust API/PostgreSQL engine slice and the proposed ODK Central, Baserow, n8n, and WhatsApp Cloud API integrations.

Status: the local synthetic-data engine slice is **implemented and verified locally** (2026-12-29; see the [Local verification record](../../../README.md#local-verification-record-2026-12-29)) for event validation, PostgreSQL `event_ledger` deduplication/replay/conflict, rejection ledgering, concurrency, Redis fail-open counters/cache, and the PostgreSQL-to-MongoDB timeline projection outbox (T12–T14 Verified locally). The **notification outbox, escalation, n8n ingress/dispatch, Baserow projections, and ODK/WhatsApp flows are proposed and not built**; they remain **To verify**. The canonical contract is [docs/architecture.md](../../../docs/architecture.md) (see [IDs, idempotency, and event ledger contract](../../../docs/architecture.md#ids-idempotency-and-event-ledger-contract), [Notification outbox, retry, and failure](../../../docs/architecture.md#notification-outbox-retry-and-failure), and [Escalation (one rule)](../../../docs/architecture.md#escalation-one-rule)). This skill is a working checklist, not a replacement. Do not invent API endpoints, n8n node names, Baserow upsert semantics, or provider behaviour; mark them **To verify** and track them in the [integration verification register](../../../docs/architecture.md#integration-verification-register).

## Ownership boundary (ADR 0002)

- **ODK Central** owns raw submissions, photos, and correction links. Raw evidence is not automatically immutable, and an ODK `instanceID` identifies only one raw submission.
- **PostgreSQL via the Rust API** is the sole writer for tenants, factories, assets/QR mapping, tickets/cycles/status/history, the append-only `event_ledger`, and the transactional projection outbox (and later the notification outbox). The **C++ module** owns only the pure transition/role/cycle rules behind the versioned C ABI; Rust owns HTTP/JSON, IDs, time, transactions, and idempotency.
- **Baserow** is operational UI and owner of non-engine registers/config only (PM register, report definitions, recipients, escalation thresholds, business hours). It is **not** the ticket/cycle/asset/ledger authority. Direct edits to engine-managed status/cycle fields are disabled before read-only projections are enabled (T17, not built).
- **n8n** is stateless orchestration; it has no durable business state or ledger. Execution history is not system state, and retries are safe because every lifecycle action carries a durable unique `event_id`.
- **Redis** is ephemeral and fail-open: fixed-window rate-limit counters and an applied-event result cache only. No distributed locks.
- **MongoDB** is a derived, rebuildable `ticket_events` timeline projection fed from the PostgreSQL projection outbox; it is never consulted for transitions, authorization, or idempotency.
- **One writer per transition:** only the Rust API writes engine-managed state and appends ledger rows. No direct manual edits to status/cycle fields, ticket transitions, or ledger rows.

## Normalized event envelope

Every state-affecting event carries at least:

| Field | Rule |
| --- | --- |
| `event_id` | Durable, globally unique ID for one distinct action; never reused for a different action or payload. Local API: 1–200 characters of `[A-Za-z0-9._:-]`. New ID for every later action (acknowledge, resolve, verify, Still Down, reopen, escalation). |
| `event_type` | Canonical type: `ticket.created`, `ticket.acknowledged`, `ticket.resolved`, `ticket.verified`, `ticket.still_down`, `ticket.reopened`, and (later) internal `notification.escalated`. `Closed` is never an event or status. |
| `occurred_at` | When the action happened, strict RFC 3339 with a timezone offset; normalized to UTC for the payload digest; fallback capture keeps the declared original time. |
| `received_at` / `recorded_at` | Server-side times when the ledger/timeline recorded the event; never conflate with `occurred_at`. The local API does not accept `received_at` in request bodies. |
| `tenant_id`, `factory_id` | Scope IDs present on every tenant-owned record; validated from the request path before side effects. |
| `asset_id` | Required for creation; stable asset key matching the QR label. |
| `ticket_id` | Required for lifecycle events; stable across cycles. |
| `expected_status`, `expected_cycle_no` | Lifecycle transitions carry the expected current status and cycle (integer 1–2147483647); stale expectations are rejected. |
| `actor_id`, `actor_role` | Local API: `actor_id` is 1–200 characters without control characters; `actor_role` is `operator_reporter`, `supervisor_technician`, or `owner_manager`. These are unverified caller claims with no production auth; role checks are workflow rules, not security. |
| `reason` | Required as `failed_verification` or `recurrence` only for `ticket.reopened`; absent or null for other event types. `ticket.still_down` implies the `still_down` cycle-end reason. |
| `source_submission_id`, `source_form_version` | Optional source references (for example ODK `instanceID` and form version), not raw evidence. |
| `schema_version` | Envelope/ledger schema version (local ledger defaults to 1). |

ODK `instanceID` alone is insufficient as event identity: it may seed the creation event ID, but non-ODK actions and later submissions each need their own durable unique `event_id`. Exact ID formats and generation locations for pilot integrations are **To verify**.

## Deduplication, ledger, and state

1. **Validate** strict JSON (unknown fields rejected with `400 invalid_request`), scope IDs, event type, actor fields, and reason rules. Pilot-side Baserow configuration and identity resolution are **To verify**; the local slice validates schema and treats `actor_role` as a caller claim.
2. **Claim/dedupe by `event_id` in PostgreSQL `event_ledger`.** If the ID already exists with the same payload digest, return the recorded outcome without changing state or enqueuing notifications (`200` with `replayed:true` and header `Idempotent-Replay: true`; first ticket creation is `201`). If the same `event_id` arrives with a different payload digest, return `409 event_id_conflict` and change nothing.
3. **Check the transition** against current status, expected cycle, and allowed role from [docs/mvp-scope.md](../../../docs/mvp-scope.md#events-and-allowed-transitions). The C++ pure module returns allow/deny and cycle effect; stale expectations (`409 stale_ticket_state`), invalid transitions (`422 invalid_transition`), and role denials (`403 role_not_allowed`) do not mutate state.
4. **Apply atomically:** ticket/cycle state, cycle history, the ledger row, and the projection-outbox row commit in one PostgreSQL transaction. A replay returns the prior result without duplicate state, cycle increments, ledger rows, or projections; concurrent duplicate `event_id` requests resolve to one effect (Verified locally).
5. **Enqueue, don't send inline (later; not built):** notification outbox rows join the same PostgreSQL transaction and are keyed uniquely per `(event_id, purpose, recipient)` or an enforced equivalent. Notification dispatch is a separate idempotent step; a ticket transition never waits on WhatsApp and is never rolled back by notification failure.
6. **Append-only ledger:** `event_id` is the primary key; the row stores scope IDs, `ticket_id`/`cycle_no` (resulting cycle applied or current at a rejected attempt), event type, actor/role, source references, `occurred_at`, `received_at`, payload digest, `outcome` (`applied` or `rejected`), `error_code` (required for rejected, absent for applied), and the recorded response body. PostgreSQL triggers reject `UPDATE`, `DELETE`, and `TRUNCATE`; never edit or delete ledger rows; corrections add new events.

Ledgering scope in the local slice: transition domain rejections (`stale_ticket_state`, `invalid_transition`, transition `role_not_allowed`) are ledgered as `rejected` and replay their recorded status/error. Malformed requests (`400`), scoping misses (`404`), and ticket-creation role rejections (`403` before a ticket exists) are **not** ledgered.

## Projection outbox (implemented locally)

- The transactional projection outbox is **not** the notification outbox. Each applied event writes one outbox row in the same PostgreSQL transaction as state and ledger.
- A background worker claims rows with `FOR UPDATE SKIP LOCKED`, claims/commits each row independently, and upserts MongoDB `ticket_events` idempotently by `_id = event_id` using `$setOnInsert`.
- On failure, the row is left pending and retried; attempts and a sanitized `last_error` (≤300 chars) are recorded in a separate transaction, and a poison row does not block other rows (Verified locally).
- MongoDB can lag or be unavailable; the timeline read returns `503 dependency_unavailable` when MongoDB is down, and transitions never depend on it. BSON timestamps have millisecond precision.

## Notification outbox, retries, and failure fallback (proposed; not built)

- **Enqueue, don't send inline:** a ledgered transition creates notification outbox row(s); a separate idempotent dispatch step sends via WhatsApp Cloud API. A ticket transition never waits on WhatsApp and is never rolled back by a notification failure.
- **Purposes in the pilot:** new/reopened ticket notification to the maintenance supervisor or configured recipient; escalation notification to the configured escalation contact. Other notification types need explicit scope approval.
- **Proposed states:** `Pending` → `Claimed` → `Sent`; retryable failure → `RetryScheduled` (or back to `Pending`) with `attempt_count`, `next_attempt_at`, and sanitized `last_error`; exhausted or non-retryable failure → `FailedPermanent` (dead-letter); missing/invalid opt-in → `Blocked`.
- **Retry, backoff, and dead-letter:** exact retry counts and backoff are configured and tested at setup, not assumed here. n8n trigger/retry/error-execution semantics, Baserow non-engine config, and WhatsApp provider behaviour are **To verify** (T4, T5, T6, T7) before reliance. If a provider call times out after possible acceptance, a duplicate message may be possible unless WhatsApp supports idempotency (T7, **To verify**); use manual fallback rather than blind resend.
- **Reconciliation:** periodically compare ledger, ticket state, and outbox; recover missing outbox rows under their dedupe key without re-applying state; never delete ledger rows or invent event IDs. Follow the [failed-workflow replay procedure](../../../docs/runbook.md#failed-workflow-replay).
- **Notification failure fallback:** the [manual fallback procedure](../../../docs/runbook.md#manual-fallback) reaches the supervisor/contact; the response is recorded through an approved path; failures stay visible to support and in the owner summary. Never mark a failed or blocked notification `Sent`. `Sent` means the provider accepted the request, not proof of reading.

## Escalation (one rule; proposed, not built)

- If a ticket's current cycle is still unacknowledged (`New` or `Reopened`) past the factory-configured threshold measured during that factory's business hours (timezone, shifts, holidays), enqueue **one** escalation for that cycle to the configured escalation contact (primary, optional backup).
- Dedupe key includes `ticket_id` and `cycle_no` (escalation purpose), so repeated evaluation does not duplicate it and the next cycle re-arms escalation exactly once.
- If the ticket is acknowledged before dispatch, cancel or suppress the pending escalation. Failed dispatch follows the outbox retry path and manual fallback.
- No multi-level or time-based chain exists in the pilot. The evaluation trigger, schedule, and business-hours computation are **To verify** before build.

## Tests to require before reliance

Local-slice coverage is verified locally (2026-12-29; recorded in the [Local verification record](../../../README.md#local-verification-record-2026-12-29)); remaining pilot-integration tests are still required.

- [x] **Duplicate delivery (local API):** repeating a creation or transition with the same `event_id` and payload yields one ledger row, one state change/cycle increment, and a replay response.
- [x] **Same `event_id`, different payload:** `409 event_id_conflict`, no state change.
- [x] **Out-of-order / stale events:** resolve before acknowledge; verify from `Reopened`; cycle 1 acknowledge arriving after cycle 2 starts; duplicate Still Down/Reopen after cycle increment. All rejected without mutation and replayed consistently.
- [x] **Concurrent duplicates:** concurrent identical creations, identical transitions, and distinct legal transitions from the same state resolve to one effect plus replays or one winner/one stale rejection.
- [x] **Role authorization (claim-level):** disallowed caller-claimed roles are rejected with a ledger `rejected` outcome and no state change; note there is no production authentication.
- [x] **Ledger and schema invariants:** append-only triggers reject `UPDATE`/`DELETE`/`TRUNCATE`; composite cycle FK and outcome/error-code checks hold; rejection ledger rows replay.
- [x] **Ephemeral/derived resilience:** Redis unavailability fails open without changing canonical state; MongoDB outage leaves projection rows pending and catches up; a poison outbox row does not block others.
- [ ] **ODK/n8n duplicate sync and partial-failure replay:** duplicate ODK sync, state applied but ledger/outbox missing, outbox row missing, or ledger applied with missing notification row; replay completes or returns the recorded result without duplicate tickets or messages.
- [ ] **Notification failures:** retryable failure backs off and succeeds; permanent failure dead-letters; blocked opt-in triggers manual fallback; ticket state is unchanged by any notification outcome.
- [ ] **Escalation:** escalates once per unacknowledged cycle; not repeated on re-evaluation; acknowledged-before-dispatch cancels; next cycle escalates once.
- [ ] **Reconciliation:** a missing notification outbox row can be recreated under its dedupe key without a second transition or message.
- [ ] **Alerting/runbook replay:** an operator can diagnose and replay a failed n8n/Baserow/WhatsApp path using the approved procedure.

## Checklist

- [ ] Ownership follows ADR 0002: PostgreSQL via the Rust API is the sole engine-state/ledger authority; Baserow is non-engine config/UI only; n8n is stateless; Redis and MongoDB are non-authoritative.
- [ ] Every event has its own durable `event_id`; ODK `instanceID` is only a source reference.
- [ ] `occurred_at` and `received_at`/`recorded_at` are separate; timestamps carry timezone.
- [ ] Proposed notification/escalation/integration behaviour is marked **To verify** where unconfirmed.
- [ ] `python tools/check_repo.py` passes after contract or doc changes.
