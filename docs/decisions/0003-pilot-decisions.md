# ADR 0003: Pilot Decisions — Dispatch Interface, Engine-Owned Notification Config, Escalation Scheduler, Pilot Auth

- **Status:** Accepted for pilot (2026-12-30; owner decisions recorded the same day)
- **Date:** 2026-12-30
- **Deciders:** FactoryBoy founder/product owner
- **Related:** [ADR 0002](0002-engine-service.md), [Architecture](../architecture.md), [MVP scope](../mvp-scope.md), [Glossary](../../README.md#glossary)

## Context

The local engine slice had reached a point where every remaining backend item was blocked on owner decisions (see the local build guide's open-decisions list). On 2026-12-30 the owner accepted four recommendations, recorded here so the build can proceed without silently reinterpreting [ADR 0002](0002-engine-service.md). Where this ADR narrows ADR 0002's ownership assignments for the pilot, the change is explicit below; everything else in ADR 0002 stands.

## Decision

### 1. Notification dispatch interface: claim endpoint on the Rust API

n8n (the proposed stateless dispatcher) polls a claim endpoint on the Rust API. The engine atomically leases pending notification outbox rows to the caller and records dispatch outcomes through a callback endpoint. n8n never receives PostgreSQL credentials and never reads engine tables directly; the Rust API remains the sole writer of outbox state, preserving ADR 0002's no-dual-write rules. Lease, retry, and failure semantics are recorded in outbox rows so `GET .../notifications` keeps full visibility.

**Implemented and verified locally (2026-12-30):** `POST .../notifications/claim` leases eligible rows in one atomic statement (`FOR UPDATE SKIP LOCKED`, oldest first; claim size 1–100 default 20; lease 1–600 seconds default 60; expired leases can be taken over, incrementing the attempt count) and `POST .../notifications/{outbox_id}/outcome` records `sent` / `retry` / `failed_permanent` with a pilot retry policy (fixed 60-second backoff, 5-attempt budget failing permanently in the same statement, sanitized 1–500-character errors). Rows with an empty recipient (unconfigured factory) are visible but never claimable. The n8n notification dispatcher workflow (`integrations/n8n/factoryboy-notification-dispatcher.json`) is built and locally tested against the live local engine and a local WhatsApp Cloud API stub (`tools/n8n_dispatch_drill.py`, 40 checks, 2026-12-31); real WhatsApp provider behaviour, provider-side opt-in/`blocked` handling, and deployed activation remain **To verify** (T5-T7).

### 2. Notification and escalation configuration: engine-owned for the pilot

Recipients (`ticket.new`, `ticket.reopened`, `escalation` purposes), the per-factory escalation threshold, business hours, and holidays live in **PostgreSQL** and are managed through the admin API. This supersedes ADR 0002's assignment of these specific configuration items to Baserow **for the pilot only**; the PM register, report definitions, and other non-engine registers remain Baserow-owned, and Baserow may take over this configuration after the pilot (a migration decision at that point, not now). Rationale: dispatch and escalation are blocked on this configuration existing, Baserow is not yet integrated, and keeping the outbox's recipient resolution inside the engine's transactions preserves a single source of truth.

**Implemented and verified locally (2026-12-30):** migration `202612300004_notification_config.sql` adds `notification_recipients` (unique per tenant/factory/purpose/destination; WhatsApp channel only in the pilot), `escalation_settings` (one row per factory, threshold minutes 1–10080, enable flag), `business_hours` (ISO weekday windows in local time, single-day windows only, no rows configured means the escalation rule never fires), and `factory_holidays` (factory-local dates). Ticket creation and reopen now resolve active recipients inside the ticket transaction and enqueue one outbox row per recipient; factories without configured recipients keep one empty-recipient row (visible as unaddressed, never silently dropped).

### 3. Escalation trigger: engine-internal scheduler worker

A background worker inside the Rust API periodically evaluates the single escalation rule (unacknowledged current cycles past the configured threshold, during configured business hours in the factory's timezone, excluding holidays) and enqueues escalation notifications transactionally. This assumes the **single-instance pilot deployment**; a multi-instance deployment would need external coordination or a leader election, which is out of pilot scope and documented as such. **Implemented and verified locally (2026-12-30):** migration `202612300005_escalation_scheduler.sql` adds `escalation_firings` (one row per ticket and cycle, `UNIQUE (ticket_id, cycle_no)`) and lets `notification_outbox` carry escalation rows referencing a firing instead of a ledger event; the worker (`engine/crates/infra/src/escalation.rs`) evaluates eligible cycles in SQL using the factory timezone (`pg_timezone_names`), business-hour windows, holidays, and business-minutes elapsed since the cycle opened, then records the firing and enqueues one outbox row per active `escalation` recipient (or one empty-recipient row) in a single transaction. Acknowledging a cycle marks its queued but unclaimed escalation rows `blocked`, and the claim endpoint excludes escalation rows whose cycle is no longer unacknowledged. The 60-second poll default is configured by `FB_ESCALATION_POLL_MS` (500 ms in Compose for e2e); multi-instance coordination, the real deployment clock/timezone operations, and provider-side delivery remain **To verify** (T5–T7).

### 4. Pilot authentication: hardened bearer tokens

The pilot uses the existing token model, hardened: TLS terminated at a reverse proxy in front of the API, the local bootstrap secret disabled in production, per-actor tokens issued during onboarding, token rotation/revocation (already implemented), and SHA-256-only token storage (already implemented). SSO/MFA and an identity provider are deferred past the pilot. This is an explicit, time-boxed acceptance of the T3 local prototype auth shape for the pilot only; production identity/auth beyond the pilot remains **To verify** (T3 production scope in the [verification register](../architecture.md#integration-verification-register)), and the hardening steps themselves (TLS, disabled bootstrap, deployment secrets) are **To verify** on the target deployment.

## Consequences

- The engine's API surface grows by configuration endpoints (recipients, escalation settings, business hours, holidays) and the dispatch claim/outcome endpoints; each needs the same strict validation, scoping, and e2e coverage as existing endpoints.
- Recipient destinations are phone numbers in production: personal data. Local runs use synthetic values only; DPDP consent/retention handling for real numbers remains **To verify** before any real customer data.
- Baserow's role is unchanged for the PM register and reports; after the pilot, moving notification/escalation config to Baserow would be a new decision with a migration path.
- The escalation scheduler makes the API process responsible for time-based behaviour; its correctness depends on factory timezone, business-hours, and holiday data being configured correctly at onboarding.
- ADR 0002 remains authoritative except for the pilot ownership change in decision 2; ADR 0002's Baserow row is read as amended by this ADR for the pilot.

## Validation items

- ~~Claim/outcome endpoint contract, lease expiry, and retry semantics~~ — **Verified locally (2026-12-30)** in the root README's [Local verification record](../../README.md#local-verification-record-2026-12-29); the n8n notification dispatcher workflow is locally tested against a local WhatsApp Cloud API stub (2026-12-31; T23), while real WhatsApp provider delivery remains **To verify** (T5-T7).
- Escalation scheduler evaluation (threshold, business hours in the factory timezone, holidays, once-per-cycle dedupe, acknowledgement suppression): **Verified locally (2026-12-30)** in the root README's [Local verification record](../../README.md#local-verification-record-2026-12-29); multi-instance coordination remains out of pilot scope and **To verify** if needed, and provider-side WhatsApp delivery remains **To verify** (T5–T7).
- Pilot auth hardening: locally verified (2026-12-31) for `FB_ENV=production` fail-closed bootstrap disable, the `create-admin <actor_id>` first-admin CLI, `/v1/me`, and the `GET /action` page HTTP contract (see the root README's [Local verification record](../../README.md#local-verification-record-2026-12-29)). TLS at a reverse proxy, secret-manager deployment, production identity/SSO/MFA, and browser/device UAT on the target deployment: **To verify**.
- Configuration foundation (tables, admin API, recipient resolution at enqueue): **Verified locally (2026-12-30)** in the root README's [Local verification record](../../README.md#local-verification-record-2026-12-29).
