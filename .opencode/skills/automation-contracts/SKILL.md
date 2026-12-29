---
name: automation-contracts
description: Use when designing or reviewing FactoryBoy event envelopes, deduplication, the event ledger, outbox retries, the escalation rule, or replay and duplicate tests.
---

# Automation Contracts

Use this skill when designing or reviewing FactoryBoy's event envelope, deduplication, event ledger, notification outbox, escalation rule, or replay and duplicate tests across ODK Central, Baserow, n8n, and WhatsApp Cloud API.

All of this is **Proposed**; nothing is implemented. The canonical contract is [docs/architecture.md](../../../docs/architecture.md) (see [IDs, idempotency, and event ledger contract](../../../docs/architecture.md#ids-idempotency-and-event-ledger-contract), [Notification outbox, retry, and failure](../../../docs/architecture.md#notification-outbox-retry-and-failure), and [Escalation (one rule)](../../../docs/architecture.md#escalation-one-rule)). This skill is a working checklist, not a replacement. Do not invent API endpoints, n8n node names, Baserow upsert semantics, or provider behaviour; mark them **To verify** and track them in the [integration verification register](../../../docs/architecture.md#integration-verification-register).

## Ownership boundary

- **ODK Central** owns raw submissions, photos, and correction links. Raw evidence is not automatically immutable, and an ODK `instanceID` identifies only one raw submission.
- **Baserow** owns current ticket/cycle state, assets, configuration, the event ledger, and the notification outbox.
- **n8n** is stateless orchestration. Its execution history is not system state, and "stateless" still requires durable deduplication in the Baserow ledger.
- **One writer per transition:** only validated orchestration writes status/cycle fields and appends ledger rows. No direct manual edits to status/cycle fields, ticket transitions, or applied ledger rows.

## Normalized event envelope

Every state-affecting event carries at least:

| Field | Rule |
| --- | --- |
| `event_id` | Durable, globally unique ID for one distinct action; never reused for a different action or payload. New ID for every later action (acknowledge, resolve, verify, Still Down, reopen, escalation). |
| `event_type` | Canonical type: `ticket.created`, `ticket.acknowledged`, `ticket.resolved`, `ticket.verified`, `ticket.still_down`, `ticket.reopened`, and internal `notification.escalated`. `Closed` is never an event or status. |
| `occurred_at` | When the action happened, ISO 8601 with timezone/UTC; for fallback capture keep the declared original time. |
| `received_at` | When orchestration received the event; never conflate with `occurred_at`. |
| `tenant_id`, `factory_id` | Scope IDs present on every tenant-owned record; validate tenant/factory before side effects. |
| `asset_id` | Required for creation; stable asset key matching the QR label. |
| `ticket_id` | Required for lifecycle events; stable across cycles. |
| `cycle_no` | Integer cycle the event applies to (starting at 1); the expected cycle is validated for lifecycle transitions. |
| `actor` | Actor ID and proposed role (`actor_id`, `actor_role`), used for authorization checks and the audit trail. |
| `payload` | Only fields needed for the transition (for example `reason` such as `still_down`, `failed_verification`, or `recurrence`, or corrected references). No secrets or unnecessary personal data. |
| `source` | Source reference where relevant: `source_submission_id` (ODK `instanceID`) and form/version (`source_form_version`), plus the event `schema_version`. |

ODK `instanceID` alone is insufficient as event identity: it may seed the creation event ID, but non-ODK actions and later submissions each need their own durable unique `event_id`. Exact ID formats and generation locations are **To verify**.

## Deduplication, ledger, and state

1. **Validate** schema, scope IDs, actor identity, and the proposed role using Baserow configuration.
2. **Claim/dedupe by `event_id` before any side effect.** If the ID already exists in the ledger, return the recorded outcome without changing state or enqueuing notifications. If the same `event_id` arrives with a different payload, flag the conflict and change nothing.
3. **Check the transition** against current status, expected cycle, and allowed role from [docs/mvp-scope.md](../../../docs/mvp-scope.md#events-and-allowed-transitions). Reject invalid transitions without mutation.
4. **Apply recoverably:** ticket/cycle changes, the ledger row, and outbox rows must be consistent or recoverable. Replay after partial failure must complete or return the prior result with no duplicate state, cycle increments, ledger rows, or notifications.
5. **Append-only ledger:** store `event_id`, scope IDs, event type, ticket/cycle reference, actor and role, source reference, timestamps, payload digest, outcome (`applied` or `rejected`), rejection reason, result summary, linked outbox IDs, and schema version. Never edit or delete applied rows; corrections add new events.
6. **Ledger dedupe key** is `event_id`; outbox dedupe is per `(event_id, purpose, recipient)` or an equivalent enforced key. **To verify before reliance:** Baserow's unique/upsert enforcement and consistent multi-table write behaviour (T4, T8). Optimistic status checks alone do not prevent concurrent duplicates.

## Outbox, retries, and failure fallback

- **Enqueue, don't send inline:** a ledgered transition creates outbox row(s); a separate idempotent dispatch step sends via WhatsApp Cloud API. A ticket transition never waits on WhatsApp and is never rolled back by a notification failure.
- **Purposes in the pilot:** new/reopened ticket notification to the maintenance supervisor or configured recipient; escalation notification to the configured escalation contact. Other notification types need explicit scope approval.
- **Proposed states:** `Pending` → `Claimed` → `Sent`; retryable failure → `RetryScheduled` (or back to `Pending`) with `attempt_count`, `next_attempt_at`, and sanitized `last_error`; exhausted or non-retryable failure → `FailedPermanent` (dead-letter); missing/invalid opt-in → `Blocked`.
- **Retry, backoff, and dead-letter:** exact retry counts and backoff are configured and tested at setup, not assumed here. n8n trigger/retry/error-execution semantics and Baserow outbox atomicity are **To verify** (T4, T5, T6) before reliance. If a provider call times out after possible acceptance, a duplicate message may be possible unless WhatsApp supports idempotency (T7, **To verify**); use manual fallback rather than blind resend.
- **Reconciliation:** periodically compare ledger, ticket state, and outbox; recover missing outbox rows under their dedupe key without re-applying state; never delete ledger rows or invent event IDs. Follow the [failed-workflow replay procedure](../../../docs/runbook.md#failed-workflow-replay).
- **Notification failure fallback:** the [manual fallback procedure](../../../docs/runbook.md#manual-fallback) reaches the supervisor/contact; the response is recorded through an approved path; failures stay visible to support and in the owner summary. Never mark a failed or blocked notification `Sent`. `Sent` means the provider accepted the request, not proof of reading.

## Escalation (one rule)

- If a ticket's current cycle is still unacknowledged (`New` or `Reopened`) past the factory-configured threshold measured during that factory's business hours (timezone, shifts, holidays), enqueue **one** escalation for that cycle to the configured escalation contact (primary, optional backup).
- Dedupe key includes `ticket_id` and `cycle_no` (escalation purpose), so repeated evaluation does not duplicate it and the next cycle re-arms escalation exactly once.
- If the ticket is acknowledged before dispatch, cancel or suppress the pending escalation. Failed dispatch follows the outbox retry path and manual fallback.
- No multi-level or time-based chain exists in the pilot. The evaluation trigger, schedule, and business-hours computation are **To verify**.

## Tests to require before reliance

- [ ] **Duplicate delivery:** each event type delivered twice (and ODK duplicate sync) yields one ledger row, one transition or cycle increment, and one active outbox row per intended notification.
- [ ] **Same `event_id`, different payload:** conflict flagged, no state change, no notification.
- [ ] **Partial-failure replay:** state applied but ledger row missing; ledger row applied but outbox row missing. Replay completes or returns the recorded result without duplicates.
- [ ] **Out-of-order / stale events:** resolve before acknowledge; verify from `Reopened`; cycle 1 acknowledge arriving after cycle 2 starts; duplicate Still Down/Reopen after cycle increment. All rejected without mutation.
- [ ] **Concurrent duplicates:** two workers process the same event at once; only one succeeds (depends on the Baserow uniqueness mechanism, To verify).
- [ ] **Notification failures:** retryable failure backs off and succeeds; permanent failure dead-letters; blocked opt-in triggers manual fallback; ticket state is unchanged by any notification outcome.
- [ ] **Escalation:** escalates once per unacknowledged cycle; not repeated on re-evaluation; acknowledged-before-dispatch cancels; next cycle escalates once.
- [ ] **Role authorization:** unauthorized actors are rejected with a ledger `rejected` outcome and no state change.
- [ ] **Reconciliation:** a missing outbox row can be recreated under its dedupe key without a second transition or message.

## Checklist

- [ ] Every event has its own durable `event_id`; ODK `instanceID` is only a source reference.
- [ ] `occurred_at` and `received_at` are separate; timestamps carry timezone.
- [ ] Tools and integrations are marked **To verify** where behaviour is unconfirmed.
- [ ] `python tools/check_repo.py` passes after contract or doc changes.
