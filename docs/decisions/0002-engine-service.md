# ADR 0002: Engine Service (Rust Core + C++ Transition Module) and Ownership

- **Status:** Proposed (2026-12-29; local slice implemented and verified locally, with 2026-12-30 ticketing read/integrity, directory read/QR, notification outbox/QR-replacement, owner-summary metrics, notification/escalation configuration, dispatch claim/outcome, and escalation scheduler addenda). Notification recipients, escalation threshold, business hours, and holidays moved to engine ownership for the pilot by [ADR 0003](0003-pilot-decisions.md) (2026-12-30); read the Baserow ownership row below as amended for the pilot.
- **Date:** 2026-12-29
- **Deciders:** FactoryBoy founder/product owner (to confirm)
- **Related:** [Architecture](../architecture.md), [MVP scope](../mvp-scope.md), [ADR 0001](0001-stack.md), [Glossary](../../README.md#glossary)

## Context

Application development is starting with a production stack that requires **Rust and C++**, alongside **PostgreSQL, Redis, and MongoDB** requested for the product. The existing architecture keeps ODK Central, Baserow, n8n, and WhatsApp in scope; the engine service is **added alongside** them, not a replacement.

The first milestone is a runnable vertical slice: local Docker Compose for PostgreSQL, Redis, and MongoDB; migrations; a Rust API with health checks, tenant/factory/asset/ticket creation, ticket transitions, and read endpoints; a bounded native C++ module for deterministic transition rules with native tests; and end-to-end tests. This slice is a **local, standalone, synthetic-data prototype** with no production auth and no pilot deployment; it is not a validated system. It has since been implemented and verified locally on 2026-12-29, including a local prototype bearer-token/role-membership auth subset (T3); see [Implementation and verification status](#implementation-and-verification-status-2026-12-29).

## Decision

### Ownership / source-of-truth matrix

| Data or concern | Authoritative owner | Other components | Rule |
| --- | --- | --- | --- |
| Raw evidence and photos | **ODK Central** | PostgreSQL stores only source references (`source_submission_id`, `source_form_version`) | Raw evidence is not automatically immutable. Corrections are new linked submissions, never silent edits; no raw photos or free-text evidence are copied into PostgreSQL or MongoDB. |
| Tenant, factory, asset, QR mapping | **PostgreSQL via Rust API** (sole writer) | Baserow shows a read-only projection later | IDs, scoping, and one-to-one asset/QR mapping; no other writer. |
| Ticket current status, `cycle_no`, cycle history, timestamps | **PostgreSQL via Rust API**; the C++ module validates transitions | Baserow shows read-only projections for engine-managed fields later; `Closed` is a derived reporting label only | Only the Rust API mutates ticket/cycle state. Direct Baserow status/cycle edits are disabled. |
| Lifecycle commands, `event_id` dedupe, payload digest, ledger outcome | **PostgreSQL `event_ledger`** (append-only, written by the Rust API in the same transaction as the state change) | n8n is stateless and has no durable business state or ledger; Baserow is not the ledger | One row per `event_id`; replays return the recorded outcome; same ID with a different payload is a conflict with no mutation. |
| Transition, role, and cycle rules | **C++ linked module** (pure functions; no I/O, IDs, or clock) | Rust passes status, event type, actor role, and cycle context; C++ returns allow/deny and cycle effect | Versioned C ABI; Rust owns HTTP, JSON, IDs, time, database access, and idempotency. |
| Notification outbox (**foundation implemented locally; dispatch To verify**) | **PostgreSQL** in the same transaction as the ticket change (written by the Rust API) | n8n dispatches outbox rows; WhatsApp Cloud API sends outbound messages | At most one active row per event/purpose/recipient; a ticket transition never waits on WhatsApp. |
| PM register, report definitions, recipients, escalation thresholds, business hours | **Baserow** (unchanged) | Engine reads only what it needs later; not engine-managed in the slice | Operational configuration owned by Baserow until an explicit decision moves it. |
| Orchestration workflow definitions | **n8n** | No durable business state | Workflows call the Rust API for lifecycle actions and dispatch outbox rows; retries are safe because of `event_id` deduplication. |
| Ticket timeline read model | **MongoDB** (`ticket_events`), rebuildable projection | Fed from the PostgreSQL transactional outbox via idempotent upsert by `event_id` | Never consulted for transitions, authorization, or idempotency; can be dropped and rebuilt. |
| Rate-limit counters and event-result cache | **Redis**, ephemeral | Engine reads/writes after commit or for counters only | No locks; fail-open; loss never changes canonical state. |
| Identity, authentication, role mapping | **Production: Unresolved; To verify.** Local prototype slice: PostgreSQL `actors`/`actor_tokens`/`factory_memberships` via Rust API (T3 local subset) | Local slice uses opaque bearer tokens (SHA-256 hashes only) and per-factory memberships; lifecycle requests derive actor from token and select a held role. No production identity provider/session/MFA; body `actor_id`/`actor_role` are optional assertion/selector only | Must be resolved before any non-local or real-customer use. |
| Secrets and credentials | **External secret store/environment** outside this repo | Components receive only scoped credentials | Never in docs, config examples, logs, or Git. |

### Relationship to ADR 0001 (partial supersession)

[ADR 0001](0001-stack.md) is **partially superseded** by this ADR: where ADR 0001 says Baserow owns ticket/cycle state, assets, the event ledger, and the outbox, and n8n enforces transitions, **PostgreSQL via the Rust API now owns those engine-managed concerns**, with the C++ module enforcing the transition rules. ODK Central, Baserow, n8n, and WhatsApp remain deployed and in scope with the responsibilities above. ADR 0001 is not rewritten; this note records the changed ownership.

### No-dual-write rules

- **One writer per aggregate:** each aggregate (tenant/factory/asset/ticket/cycle) has exactly one authoritative writer, the Rust API backed by PostgreSQL.
- **Event ledger:** `event_id` is the primary key of `event_ledger`. A replay with a recorded `event_id` returns the recorded outcome without mutation. The same `event_id` with a different payload is rejected as a conflict with no mutation.
- **Baserow is one-way projection only:** lifecycle actions go through the Rust API. Direct Baserow edits to engine-managed status/cycle fields are disabled. Freeze those edits before enabling projections (later, T17).
- **MongoDB projection:** fed only from the PostgreSQL transactional outbox; idempotent upsert keyed by `event_id`. Losing or lagging the projection never blocks transitions.
- **Redis writes:** only after commit (event-result cache) or as rate-limit counters; loss never changes canonical state.
- **ODK identity:** an ODK `instanceID` may seed the creation event ID only; every later action gets a new `event_id`.

### Database roles and boundaries

- **PostgreSQL - canonical:** tenants, factories, assets/QR mapping, tickets, cycles, cycle history, timestamps, append-only `event_ledger`, transactional projection outbox, and the notification outbox foundation.
- **Redis — bounded ephemeral:** rate-limit counters and event-result cache only. No distributed locks; the engine fails open on Redis unavailability.
- **MongoDB — rebuildable read model:** `ticket_events` timeline projection only. No raw photos, free-text evidence, phone numbers, or secrets. Same retention as PostgreSQL tenant/ticket data; first component to defer if scope shrinks.
- **Baserow — operational UI and non-engine config:** PM register, report definitions, recipients, escalation thresholds, business hours, and read-only projections of engine-managed fields later.
- **ODK Central — raw evidence:** submissions, photos, form versions, and linked corrections.

### C++ boundary summary

- Pure functions behind a **versioned C ABI** using fixed-width integers.
- No STL types, heap allocation, exceptions, or RTTI across the boundary; no I/O, IDs, or clock access.
- Owns the transition matrix (status × event × role) and cycle arithmetic (`cycle_no` starts at 1 and increments only on entry to `Reopened`).
- Rust owns HTTP/JSON, IDs, time, database transactions, and idempotency.

### Migration implication

The vertical slice is a **local standalone synthetic-data prototype on localhost**, with local prototype bearer-token auth only (no production identity provider); it is **not a pilot system** and must not hold customer data. A later pilot path requires: n8n → Rust API event ingress, Baserow read-only projections, freezing direct Baserow edits to engine-managed fields, a one-time import/reconcile of existing Baserow ticket/asset data, and a cutover decision (T17). Backups, exports, and the [runbook](../runbook.md) must add PostgreSQL and MongoDB. **Never run Baserow and the engine as competing ticket authorities.**

### Implementation and verification status (2026-12-29)

The local slice described above is implemented and verified locally against synthetic data; a verification summary is in the root README's [Local verification record](../../README.md#local-verification-record-2026-12-29); detailed commands, environment, and observed image digests are kept outside the public repository. The implemented slice covers the C++ transition module, Rust workspace (`core`, `engine-ffi`, `infra`, `api`), PostgreSQL schema/ledger/projection outbox/notification outbox foundation/auth tables, Redis fail-open rate limit and event cache, MongoDB timeline projection, Docker Compose, and end-to-end tests. It includes a **local prototype auth subset** (T3): opaque bearer tokens with SHA-256-only storage, platform-admin APIs for actors/tokens/memberships, optional local bootstrap secret, token-derived lifecycle actor identity, and per-factory role memberships. It has no **production** authentication/identity provider, UI, ODK/Baserow/n8n/WhatsApp integration, n8n/WhatsApp notification dispatch execution (the engine stores and leases outbox rows and schedules escalations, but nothing sends messages), PM register, reporting, or AI.

This ADR remains **Proposed**: acceptance, production auth/identity/security, target-deployment re-verification (including re-running T11–T16 outside this local Windows/Docker setup), pilot integrations (T17), backups/restore, legal/DPDP review, and commercial validation are open.

## Consequences

- **Positive:** one canonical transactional store gives enforceable `event_id` idempotency; deterministic transition rules are testable in isolation; Redis and MongoDB are bounded and non-authoritative; ODK evidence and Baserow operational config keep their existing roles.
- **Cost:** more components to deploy, back up, and monitor (Rust service, PostgreSQL, Redis, MongoDB, C++ build toolchain). The C++ ABI and Rust parity must be kept in lockstep.
- **Validation debt:** engine items T11–T16 and the T3 local prototype auth subset are **Verified locally** (2026-12-29) for the synthetic-data prototype only; T3 production identity/auth and interfaces, T17, and pilot integration items T1–T10 remain **To verify** in [architecture.md](../architecture.md#integration-verification-register). Re-verify on the target deployment before any non-local use.

## Validation items

| Item | Status | Needed before |
| --- | --- | --- |
| Rust crate APIs/versions and GNU toolchain linking the built binary (T11) | Verified locally (2026-12-29; recorded in [README](../../README.md#local-verification-record-2026-12-29)) | Re-verify on target deployment; before any non-local use |
| PostgreSQL schema/migrations and transactional idempotency under concurrent duplicate `event_id` (T12) | Verified locally (2026-12-29; recorded in [README](../../README.md#local-verification-record-2026-12-29)) | Re-verify on target deployment; before any non-local use |
| Redis rate-limit/event-cache fail-open behaviour (T13) | Verified locally (2026-12-29; recorded in [README](../../README.md#local-verification-record-2026-12-29)) | Re-verify on target deployment; before any non-local use |
| MongoDB projection upsert/idempotency and lag (T14) | Verified locally (2026-12-29; recorded in [README](../../README.md#local-verification-record-2026-12-29)) | Re-verify on target deployment; before any non-local use |
| Docker Compose images/healthchecks/startup and API readiness (T15) | Verified locally (2026-12-29; recorded in [README](../../README.md#local-verification-record-2026-12-29)) | Re-verify on target deployment; local run documentation is kept outside the public repository |
| C++ ABI layout/parity with Rust and exhaustive transition matrix (T16) | Verified locally (2026-12-29; recorded in [README](../../README.md#local-verification-record-2026-12-29)) | Re-verify on target deployment; before any non-local use |
| Local prototype lifecycle auth subset (T3): bearer tokens, actor/membership admin API, token-derived actor/role on lifecycle endpoints | Verified locally (2026-12-29; recorded in [README](../../README.md#local-verification-record-2026-12-29)) | Production identity/auth provider, role governance, and action UI remain To verify before non-local use |
| Deferred: Baserow read-only projection and n8n → Rust API ingress (T17) | To verify | Pilot integration/cutover |
