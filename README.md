# FactoryBoy

FactoryBoy is a proposed **Factory Maintenance Registry** for Indian SMB factories. The pilot workflow covers offline QR-based breakdown capture, ticket routing and escalation, a basic preventive-maintenance (PM) register, and short owner reporting. Optional local AI triage is deferred and off by default. FactoryBoy is unrelated to the Python `factory_boy` library.

**Status (2026-12-31):** Documentation plus a **local synthetic-data Rust + C++ engine vertical slice implemented and verified locally**. The slice includes the pure C++ transition engine, Rust FFI/core crates, Axum HTTP API, PostgreSQL/Redis/MongoDB persistence, local prototype bearer-token authentication with per-factory role memberships (T3 local subset), ticket-list read API with event-time and source-submission integrity hardening, a dedicated ODK submission ingestion endpoint for n8n-forwarded references, directory read APIs for tenants/factories/assets and QR asset lookup, a transactional notification outbox foundation with visibility reads and asset QR replacement, an owner-summary ticket-metrics read, engine-owned notification/escalation configuration (recipients, threshold, business hours, holidays; [ADR 0003](docs/decisions/0003-pilot-decisions.md)) with per-recipient enqueue resolution, the notification dispatch claim/outcome interface with lease and retry semantics, the engine-internal escalation scheduler ([ADR 0003](docs/decisions/0003-pilot-decisions.md)), the engine-owned PM register, assembled owner-summary delivery snapshots ([ADR 0004](docs/decisions/0004-pm-register-and-owner-summary.md)), the ODK submission ingestion endpoint with reporter attribution and ingest-service flag, production-mode `FB_ENV` gating with the `create-admin` first-admin CLI, a minimal engine-served lifecycle action page (`GET /action`, `GET /v1/me`; [ADR 0005](docs/decisions/0005-lifecycle-action-and-reporter-attribution.md), Proposed), Docker Compose stack, and end-to-end tests, plus ODK breakdown/correction form artifacts (XLSForms, XForms, synthetic media) built and statically validated offline, uploaded/published and exercised on a local self-hosted ODK Central instance, and the ODK→engine n8n forwarding workflow (tested locally against a mock Central OData endpoint, the local Central instance, and the live local engine); commands and outcomes are recorded in the [Local verification record](#local-verification-record-2026-12-29) (including the 2026-12-30 addenda and the 2026-12-31 ODK form/n8n forwarding, live local Central, and lifecycle-action/reporter-attribution addenda). It is a localhost-only prototype with no production authentication or identity provider and is **not** a pilot product: there is no pilot customer, deployment, revenue, production auth, deployed UI, or validated vendor integration, and the n8n dispatcher workflow, WhatsApp path, deployed ODK Central/n8n, and outbound owner-summary delivery channel are not built. The 14-day ₹30,000 contracted MRR target is an unvalidated hypothesis and has not been achieved.

## Contents

- [What it does](#what-it-does)
- [Current status](#current-status)
- [Commercial hypothesis](#commercial-hypothesis)
- [How the system fits together](#how-the-system-fits-together)
- [Ticket workflow and roles](#ticket-workflow-and-roles)
- [Databases and data ownership](#databases-and-data-ownership)
- [Repository map](#repository-map)
- [Operating the kit now](#operating-the-kit-now)
- [Engine vertical slice (implemented locally)](#engine-vertical-slice-implemented-locally)
- [Local verification record (2026-12-29)](#local-verification-record-2026-12-29)
- [Safety, privacy, and scope limits](#safety-privacy-and-scope-limits)
- [Documentation map](#documentation-map)
- [Documentation conventions](#documentation-conventions)
- [Glossary](#glossary)

## What it does

A factory operator scans an asset QR code and reports a breakdown using an offline form (photo optional/required per the pilot design). The report creates a **ticket**. A supervisor acknowledges and resolves it; the operator or owner verifies the fix. If the asset is still down, verification fails, or the problem recurs, the ticket is **reopened** on the same ticket as a new work cycle that must be acknowledged again. The owner gets a short summary; one escalation rule covers unacknowledged tickets during business hours.

The narrow two-week pilot hypothesis:

- **Scope:** 10–25 critical assets per factory; one offline breakdown form with photo/QR; one ticket workflow; one PM checklist/register; one escalation rule; one short owner summary.
- **Deferred:** full PM recurrence engine, AI triage, multi-language/multi-country rollout, custom reports, notifications/dashboards/UI not built yet.
- **Explicitly out of scope:** PLC/sensor integration, ERP, inventory, CCTV, predictive maintenance, AI autopilot, inbound WhatsApp actions during the pilot, per-client hardware or servers.

**Ideal customer:** single-site Indian SMB factories with recurring breakdowns reported by paper/phone/WhatsApp, a named owner/manager sponsor, a supervisor or technician, 10–25 nominated critical assets, smartphone-capable operators/supervisors, and WhatsApp notification reach. Full ICP and disqualifiers: [docs/pilot-offer.md](docs/pilot-offer.md).

## Current status

| Area | Status | Notes |
| --- | --- | --- |
| Documentation scaffold, ADRs, repository checker | **Present and checked** | `python tools/check_repo.py` passes. |
| C++ transition module (`engine/native/engine`) | **Implemented; native tests pass locally (2026-12-29)** | Pure C ABI v1; exhaustive transition matrix, input validation, null-pointer and cycle/reason checks; 10,012 C++ checks passed. |
| Rust FFI wrapper (`engine/crates/engine-ffi`) and complete C++ transition coverage | **Implemented; tests pass locally (2026-12-29)** | Links the C++ static library on Windows GNU; layout/FFI tests pass; build/test binary needs no MinGW C++ runtime DLLs. |
| Rust workspace (`core`, `engine-ffi`, `infra`, `api`) | **Implemented locally; 44 Rust tests pass (2026-12-31)** | `core` 26 tests (7 digest + 7 event-time + 6 transitions + 6 wire), `engine-ffi` 7, `infra` projection sanitization 1, `api` 10 config/deployment-mode tests. |
| Rust API + PostgreSQL/Redis/MongoDB + Compose + e2e | **Implemented locally as a synthetic-data prototype; verified locally (2026-12-31)** | All four Compose services healthy; `engine/tests/e2e.py` PASS with 4,304 checks across sections 1–24. Verification-register T3 (local prototype subset) and T11–T16, T18–T22 are **Verified locally** only, not pilot-validated. |
| Ticket list read API and integrity hardening | **Implemented locally; verified locally (2026-12-30)** | Membership/admin-scoped `GET .../tickets` with strict filters and keyset pagination; 300-second future-skew limit and monotonic current-cycle `occurred_at`; per-factory `source_submission_id` uniqueness (`409 source_submission_conflict`); PostgreSQL CHECK constraints and indexes. |
| Directory read APIs and QR lookup | **Implemented locally; verified locally (2026-12-30)** | Admin-only tenant/factory lists and tenant detail; membership/admin-scoped factory detail, asset list/detail, and exact trimmed QR lookup within a factory; shared keyset cursor and directory indexes. |
| ODK submission ingestion endpoint | **Implemented locally; verified locally (2026-12-30; reporter attribution 2026-12-31)** | Dedicated `POST .../ingest/odk/submissions` for n8n-forwarded ODK breakdown references: strict minimal body (`submission_id`, `form_version`, `asset_id`, `occurred_at`, optional `actor_id`/`actor_role`, optional `reporter`), raw-evidence fields rejected (`400`), derived `event_id = odk:{submission_id}` replaying idempotently, source references stored, same role/scope boundaries as ticket creation. A `reporter` differing from the token actor requires an admin-flagged ingest-service actor and a reporter actor holding `operator_reporter` in the factory (ADR 0005); otherwise `403`/`400` and no ticket. The ODK form artifacts and n8n forwarding workflow are built and locally tested (offline, mock Central, and local self-hosted ODK Central + n8n 3.7.7 + live engine on 2026-12-31; see rows below); deployed ODK Central, device testing, and production integration remain **To verify**. |
| ODK breakdown and correction forms | **Built and statically validated offline (2026-12-31); uploaded/published and exercised on local self-hosted ODK Central; not deployed or device-tested** | XLSForms, generated XForms, and synthetic media under integrations/odk/, built by tools/build_odk_forms.py; pyxform 5.0.0 (no warnings) and ODK Validate jar ("Xform is valid") passed offline; design in docs/odk-form-design.md. Local self-hosted ODK Central (2026-12-31): both forms uploaded as drafts, published with three synthetic media attachments, synthetic breakdown + photo and correction submissions accepted, OData verified. Not tested on ODK Collect and not deployed to a production Central instance (To verify). |
| n8n ODK forwarding workflow | **Built; tested locally against mock Central, local self-hosted ODK Central, and live local engine (2026-12-31); not deployed** | integrations/n8n/factoryboy-odk-forwarding.json: scheduled OData poll (pagination, Basic auth, `Accept: application/json`) → effective asset_code QR lookup (Bearer) → POST .../ingest/odk/submissions; idempotent replay, unknown-asset failure, empty window, placeholder guard, and correction-form separation tested locally with n8n 3.7.7. The live local Central test found and fixed the missing `Accept: application/json` header (Central returned `406`). Deployed ODK Central/n8n, live pagination, retry path, and correction ingestion remain To verify. |
| Notification outbox foundation and asset QR replacement | **Implemented locally; verified locally (2026-12-30)** | Transactional `notification_outbox` rows for `ticket.new`/`ticket.reopened` with an `(event_id, purpose, recipient)` dedupe key; membership/admin `GET .../notifications` visibility reads; admin-only `PATCH .../assets/{asset_id}` QR replacement (`409 qr_code_conflict`). Per-recipient enqueue resolution, the dispatch claim/outcome interface, and the escalation scheduler are implemented and verified locally; the n8n workflow and WhatsApp provider path remain **To verify**. |
| Owner-summary ticket metrics read | **Implemented locally; verified locally (2026-12-30)** | `GET .../reports/summary` computing the mvp-scope metric definitions in one PostgreSQL aggregate (acknowledgement/resolution medians, unacknowledged cycles, open age and per-status counts, repeat breakdowns, plus PM overdue/completion and delivery/escalation failure/recovery counts per ADR 0004) with a required `lookback_days` window and optional `as_of`; nothing is cached in Redis. |
| Notification and escalation configuration ([ADR 0003](docs/decisions/0003-pilot-decisions.md)) | **Implemented locally; verified locally (2026-12-30)** | Engine-owned pilot configuration in PostgreSQL: `notification_recipients` (per purpose, unique per factory/purpose/destination), `escalation_settings` (threshold minutes + enable flag), `business_hours` (ISO weekday local-time windows), `factory_holidays` (factory-local dates); admin-managed with strict validation, member/admin scoped reads; ticket create/reopen resolve active recipients inside the ticket transaction and enqueue one outbox row per recipient (empty-recipient row when unconfigured). |
| Notification dispatch claim/outcome ([ADR 0003](docs/decisions/0003-pilot-decisions.md)) | **Implemented locally; verified locally (2026-12-30)** | `POST .../notifications/claim` atomically leases eligible outbox rows to a dispatcher (`FOR UPDATE SKIP LOCKED`, oldest first, lease with takeover; claim size 1–100, lease 1–600s) and `POST .../notifications/{outbox_id}/outcome` records `sent`/`retry`/`failed_permanent` with a 60-second backoff, 5-attempt budget, and sanitized errors; unaddressed rows are never claimable. The n8n polling workflow and the WhatsApp provider path are **not built** (To verify). |
| PM register and assembled owner-summary delivery ([ADR 0004](docs/decisions/0004-pm-register-and-owner-summary.md)) | **Implemented locally; verified locally (2026-12-30)** | Engine-owned pilot PM register (`pm_items`: asset-linked checklist items, manual due dates, complete-by/on, timezone-based overdue view, create/list/complete with `409 pm_item_conflict`); extended report summary with PM overdue/completion and delivery/escalation failure counts; per-factory cadence schedule and a background worker persisting immutable owner-summary delivery snapshots (`FB_SUMMARY_POLL_MS`, single-instance pilot assumption). Outbound delivery channel remains **To verify**. |
| Escalation scheduler ([ADR 0003](docs/decisions/0003-pilot-decisions.md)) | **Implemented locally; verified locally (2026-12-30)** | Engine-internal API worker (`FB_ESCALATION_POLL_MS`, default 60s; single-instance pilot assumption) evaluates the single escalation rule in SQL using the factory timezone, business hours, holidays, and business-minutes elapsed since cycle open; records one firing per ticket/cycle in `escalation_firings` and enqueues escalation outbox rows transactionally to active `escalation` recipients (empty-recipient row when none); acknowledging suppresses queued unclaimed escalation rows to `blocked`, and stale escalation rows are never claimed. Multi-instance coordination and WhatsApp delivery remain **To verify**. |
| Local backup/restore drill | **Implemented locally; verified locally (2026-12-30)** | `python tools/backup_drill.py`: `pg_dump` to git-ignored `backups/`, restore into a disposable scratch PostgreSQL container (no host port, always removed), and automated verification of every table's row count, schema objects, data fingerprints, the append-only trigger, and CHECK constraints. Production backup encryption/schedule and target-deployment restore remain **To verify**. |
| Pilot integrations (ODK Central, Baserow, n8n, WhatsApp) | **Proposed; not built** | Integration register T1–T8, T17 are **To verify**. The engine-side ODK submission ingestion endpoint is implemented and verified locally; ODK form artifacts and the ODK→engine n8n forwarding workflow exist and were tested locally including against a local self-hosted ODK Central instance (2026-12-31); deployed ODK Central, Baserow, deployed n8n, and WhatsApp are not built or connected. |
| Prototype auth: bearer tokens, platform admin, factory role memberships | **Implemented locally; verified locally (2026-12-29; production-mode gating and ingest-service flag 2026-12-31)** | T3 local subset: opaque tokens (SHA-256 stored), admin API, `/v1/auth/bootstrap` gated by optional `FB_BOOTSTRAP_TOKEN`, membership-scoped lifecycle actions and reads, token rotation/revocation, `/v1/me` self identity, `FB_ENV=production` fail-closed bootstrap disable with `factoryboy-api create-admin` first-admin CLI, and the admin-managed ingest-service flag (ADR 0005). Not production auth; no identity provider, sessions, MFA, or deployed TLS. |
| Lifecycle action page (`GET /action`), production identity/auth, n8n/WhatsApp dispatch execution, outbound owner-summary delivery, AI triage | **Action page implemented locally (ADR 0005 Proposed); production identity/auth and dispatch delivery Proposed / deferred** | Minimal engine-served `/action` page (`GET /action`, `GET /v1/me`) lets an actor list tickets and submit lifecycle transitions with a bearer token in `sessionStorage`; verified locally by e2e contract tests (sections 23–24), not yet browser/device UAT or deployed behind TLS. Production identity provider/role mapping, SSO/MFA, Baserow UI/projections, n8n/WhatsApp dispatch execution, and outbound owner-summary delivery remain **To verify**. AI is default-off. |

## Commercial hypothesis

> **Unvalidated hypothesis — not an offer, forecast, or result.** Pricing, budget, conversion, and timelines must be confirmed with customers and counsel.

- **Target:** ₹30,000 contracted MRR within 14 days, with the first month collected by Day 14.
- **Hypothesis mix:** 3 paid factories × ₹10,000/month = ₹30,000/month; an alternative mix such as 6 × ₹5,000/month is allowed. Pricing itself is not validated.
- **MRR definition:** signed, paid monthly subscription only. Excludes letters of intent, free pilots, setup fees, and pipeline. Contracted MRR, cash collected, and go-lives are reported separately.
- **Budget caveat:** “under ₹10,000 budget” is ambiguous. Working assumption: a **one-time launch cash cap**, excluding founder time; confirm whether it is monthly and what it must cover.

Details: [docs/pilot-offer.md](docs/pilot-offer.md), [docs/mvp-scope.md](docs/mvp-scope.md), [ADR 0001](docs/decisions/0001-stack.md), [ADR 0002](docs/decisions/0002-engine-service.md).

## How the system fits together

The existing stack stays in scope; the Rust/C++ engine is added **alongside** ODK Central, Baserow, n8n, and WhatsApp. Ownership rules are decided in [ADR 0002](docs/decisions/0002-engine-service.md) and detailed in [docs/architecture.md](docs/architecture.md).

```text
Factory users (operator/reporter, supervisor/technician, owner/manager)
   |  offline QR scan, breakdown photo/form
   v
ODK Collect ---> ODK Central (raw evidence, linked corrections)
                       |
                       | submission/event references (later; To verify)
                       v
                    n8n (stateless orchestration; no durable business state)
                       |
                       | lifecycle commands (later; To verify)
                       v
      Rust API + C++ transition engine  <----> WhatsApp Cloud API (outbound later)
      (sole writer of engine-managed state)
         |
         +--> PostgreSQL: canonical tenants/factories/assets/QR,
         |                tickets/cycles/history, event_ledger,
         |                projection outbox (notification outbox foundation)
         +--> Redis: ephemeral rate-limit counters + event-result cache (fail-open)
         +--> MongoDB: rebuildable ticket_events timeline projection
         |
         +--> Baserow: operational UI + non-engine config/registers
                       (reports; read-only engine projections later)
                       Pilot deviations: recipients/escalation/business hours/
                       holidays (ADR 0003) and PM register + owner-summary
                       schedule/deliveries (ADR 0004) are engine-owned
```

- **PostgreSQL** is the single authority for engine-managed state and the append-only event ledger.
- **C++** owns only the deterministic transition matrix and cycle arithmetic behind a versioned C ABI.
- **Redis** is bounded and ephemeral: rate limits and an event-result cache only; no locks; failure never changes canonical state.
- **MongoDB** is a rebuildable read model for the ticket timeline, fed asynchronously from PostgreSQL's projection outbox. It is never consulted for transitions, authorization, or idempotency.
- **Baserow** remains operational UI and owner of non-engine registers/config; direct edits to engine-managed status/cycle fields are disabled before projections are enabled.
- **n8n** remains stateless orchestration; retries are safe because every lifecycle action carries a unique durable `event_id`.
- **ODK Central** owns raw evidence; PostgreSQL stores only source references (`source_submission_id`, `source_form_version`), never raw photos or free-text evidence.
- **No dual writers:** never run Baserow and the engine as competing ticket authorities.

Only the Rust API + C++ engine, PostgreSQL, Redis, and MongoDB parts of this diagram are implemented locally; the Rust API also serves the minimal `/action` lifecycle page as a pilot bridge (ADR 0005 Proposed), not the Baserow operational UI. ODK Central, n8n, Baserow, and WhatsApp are not deployed or connected as pilot services. The ODK form artifacts (integrations/odk/) and the ODK→engine n8n forwarding workflow (integrations/n8n/) exist and were tested locally against a mock Central endpoint, a local self-hosted ODK Central instance, and the live local engine, but no production ODK Central or n8n instance is deployed and no production integration has been run.

## Ticket workflow and roles

Canonical workflow from [docs/mvp-scope.md](docs/mvp-scope.md); the C++ engine enforces this exact matrix:

| Action / event | From → To | Allowed role(s) | Cycle effect |
| --- | --- | --- | --- |
| Create (`ticket.created`) | (none) → `New` | `operator_reporter` | Starts cycle 1 |
| Acknowledge (`ticket.acknowledged`) | `New` or `Reopened` → `Acknowledged` | `supervisor_technician` | Unchanged; fresh acknowledgement required on a reopened cycle |
| Resolve (`ticket.resolved`) | `Acknowledged` → `Resolved` | `supervisor_technician` | Unchanged |
| Verify (`ticket.verified`) | `Resolved` → `Verified` | `operator_reporter` or `owner_manager` | Unchanged; normal successful end state of a cycle |
| Still Down (`ticket.still_down`) | `Resolved` → `Reopened` | `operator_reporter` | New cycle (`cycle_no` + 1), reason `still_down` |
| Reopen (`ticket.reopened`) | `Resolved` → `Reopened` | `owner_manager` | New cycle (+1), reason `failed_verification` |
| Reopen (`ticket.reopened`) | `Verified` → `Reopened` | `owner_manager` | New cycle (+1), reason `recurrence`; prior cycle keeps `verified_at` |

Rules that always hold:

- `cycle_no` starts at 1 and increments by exactly 1 only on entry to `Reopened`.
- **`Closed` is a reporting label, never a status.** A verified ticket with no open cycle may be reported as Closed. `Verified` is the normal successful end state.
- Every lifecycle action carries a globally unique `event_id`. Replaying the same `event_id` with the same payload returns the recorded outcome without mutation. Reusing the same `event_id` with a different payload is a conflict with no mutation.
- Expected `status` and `cycle_no` are checked on each transition; stale expectations are rejected.
- An ODK `instanceID` may seed a creation event ID only; every later action needs a new `event_id`.

Roles are **proposed** and unverified. The local vertical slice has **local prototype bearer-token authentication with per-factory role memberships** (T3 local subset, Verified locally): the actor identity comes from the bearer token, and an optional `actor_role` body field selects among memberships the actor holds in that factory. It is **not production authentication**; there is no identity provider, session, MFA, or production role mapping, and prototype role checks are not a production security boundary.

## Databases and data ownership

| Store | Role in the engine slice | Authoritative? |
| --- | --- | --- |
| **PostgreSQL** | Tenants, factories, assets/QR mapping, tickets, cycles/history, append-only `event_ledger` (PK `event_id`), transactional projection outbox | **Yes — sole system of record for engine-managed state** |
| **Redis** | Rate-limit counters and short-lived event-result cache; no locks; fail-open | No — loss only resets limits/cache |
| **MongoDB** | `ticket_events` timeline projection fed from the PostgreSQL outbox; idempotent upsert by `event_id`; no raw evidence | No — derived and rebuildable |
| **ODK Central** (proposed) | Raw submissions, photos, form versions, linked corrections | Yes for raw evidence only |
| **Baserow** (proposed) | Operational UI; report definitions and other non-engine config; read-only projections later. Pilot deviations: recipients/escalation settings/business hours/holidays ([ADR 0003](docs/decisions/0003-pilot-decisions.md)) and PM register plus owner-summary schedule/deliveries ([ADR 0004](docs/decisions/0004-pm-register-and-owner-summary.md)) are engine-owned in PostgreSQL | Yes for non-engine config only |
| **n8n** (proposed) | Stateless workflow orchestration; calls the Rust API | No durable business state |

## Repository map

| Path | Purpose |
| --- | --- |
| [docs/README.md](docs/README.md) | Documentation index. |
| [docs/mvp-scope.md](docs/mvp-scope.md) | Pilot scope, workflow states/roles, evidence rules, PM minimum, metrics, acceptance scenarios, gates. |
| [docs/architecture.md](docs/architecture.md) | System context, ownership matrix, engine slice contract, idempotency, security, deployment, verification register. |
| [docs/pilot-offer.md](docs/pilot-offer.md) | Unvalidated commercial offer, ICP, pricing hypothesis, 14-day plan, gates, risks. |
| [docs/runbook.md](docs/runbook.md) | Draft procedures for fallback, daily checks, replay, backup/restore, credential rotation, incidents, AI off-switch. |
| [docs/decisions/0001-stack.md](docs/decisions/0001-stack.md) | ADR for the proposed pilot stack (partially superseded by 0002). |
| [docs/decisions/0002-engine-service.md](docs/decisions/0002-engine-service.md) | ADR for the Rust API + C++ engine, database roles, ownership and no-dual-write rules. |
| [docs/decisions/0003-pilot-decisions.md](docs/decisions/0003-pilot-decisions.md) | ADR for the 2026-12-30 pilot decisions: dispatch claim interface, engine-owned notification/escalation config, escalation scheduler, hardened bearer-token pilot auth. |
| [docs/decisions/0004-pm-register-and-owner-summary.md](docs/decisions/0004-pm-register-and-owner-summary.md) | ADR for the 2026-12-30 pilot build decisions: engine-owned PM register and owner-summary cadence/delivery snapshots for the pilot; outbound delivery To verify. |
| [docs/odk-form-design.md](docs/odk-form-design.md) | ODK breakdown and linked correction form design: rules, fields, media contracts, ingestion mapping, UAT matrix, To-verify register. |
| [integrations/odk/README.md](integrations/odk/README.md) | ODK form artifacts (XLSForms, XForms, synthetic media), rebuild/validation commands, Central upload outline (To verify), device test checklist. |
| [integrations/n8n/README.md](integrations/n8n/README.md) | n8n ODK→engine forwarding workflow export, configuration/credentials, local test records (mock Central and local self-hosted Central), failure triage, To-verify register. |
| [templates/pilot-onboarding.md](templates/pilot-onboarding.md) | Blank per-pilot onboarding checklist; copy outside the repo before filling. |
| [tools/README.md](tools/README.md) | Repository checker coverage, limitations, and indexing notes. |
| [tools/check_repo.py](tools/check_repo.py) | Read-only stdlib repository checker. |
| [tools/backup_drill.py](tools/backup_drill.py) | Local backup/restore drill: dumps the engine database, restores into a disposable scratch PostgreSQL container, and verifies the restored copy (synthetic data only). |
| [tools/build_odk_forms.py](tools/build_odk_forms.py) | Deterministic builder for the ODK XLSForms, XForms, and synthetic media; optional pyxform + ODK Validate jar validation. |
| [engine/Cargo.toml](engine/Cargo.toml) | Rust workspace manifest for the engine crates. |
| [engine/native/engine/factoryboy_engine.h](engine/native/engine/factoryboy_engine.h) | C ABI v1 header for the pure transition engine (32-byte input, 20-byte output structs). |
| [engine/crates/engine-ffi/src/lib.rs](engine/crates/engine-ffi/src/lib.rs) | Safe Rust wrapper over the C ABI and build script link. |
| [engine/crates/core/src/lib.rs](engine/crates/core/src/lib.rs) | Domain enums, transition evaluation, event-time validation, and canonical digest helpers. |
| [engine/crates/infra/src/store.rs](engine/crates/infra/src/store.rs) | PostgreSQL commands, directory/ticket/notification reads, notification/escalation configuration management and recipient resolution, notification outbox enqueue and dispatch claim/outcome, event-ledger idempotency, cycle history, and Redis cache integration. |
| [engine/crates/infra/src/escalation.rs](engine/crates/infra/src/escalation.rs) | Engine-internal escalation scheduler worker: SQL evaluation of the single escalation rule (factory timezone, business hours, holidays, business-minutes threshold) and transactional firing/outbox enqueue. |
| [engine/crates/infra/src/owner_summary.rs](engine/crates/infra/src/owner_summary.rs) | Owner-summary cadence worker: selects due enabled schedules, computes the assembled summary fresh in PostgreSQL, and persists one immutable delivery snapshot per due period in one transaction. |
| [engine/crates/infra/src/auth_store.rs](engine/crates/infra/src/auth_store.rs) | Actor, hashed bearer-token, and factory-membership persistence and authentication for the local prototype (T3 subset). |
| [engine/crates/api/src/main.rs](engine/crates/api/src/main.rs) | Axum API server startup, configuration, worker startup/shutdown, and healthcheck subcommand. |
| [engine/crates/api/src/http.rs](engine/crates/api/src/http.rs) | Router, bearer-token extractor, admin/membership checks, handlers, rate-limit middleware, request logging. |
| [engine/migrations/202612290001_init.sql](engine/migrations/202612290001_init.sql) | PostgreSQL schema, constraints, append-only ledger triggers, and projection outbox. |
| [engine/migrations/202612290002_auth.sql](engine/migrations/202612290002_auth.sql) | Actor, token, and factory-membership schema (SHA-256 token hashes; per-factory role memberships). |
| [engine/migrations/202612300001_ticketing.sql](engine/migrations/202612300001_ticketing.sql) | Ticket-list indexes, ticket/cycle timestamp CHECK constraints, and creation source-submission unique index. |
| [engine/migrations/202612300002_directory_reads.sql](engine/migrations/202612300002_directory_reads.sql) | Keyset indexes for tenant, factory, and asset read lists. |
| [engine/migrations/202612300003_notification_outbox.sql](engine/migrations/202612300003_notification_outbox.sql) | Transactional notification outbox with a `(event_id, purpose, recipient)` dedupe key, dispatch states, and ledger/ticket/cycle foreign keys. |
| [engine/migrations/202612300004_notification_config.sql](engine/migrations/202612300004_notification_config.sql) | Engine-owned notification and escalation configuration ([ADR 0003](docs/decisions/0003-pilot-decisions.md)): recipients per purpose, per-factory escalation settings, ISO weekday business-hours windows, and factory-local holidays. |
| [engine/migrations/202612300005_escalation_scheduler.sql](engine/migrations/202612300005_escalation_scheduler.sql) | Escalation scheduler support ([ADR 0003](docs/decisions/0003-pilot-decisions.md) decision 3): `escalation_firings` (once per ticket/cycle) and outbox escalation rows referencing a firing instead of a ledger event. |
| [engine/migrations/202612300006_pm_and_owner_summary.sql](engine/migrations/202612300006_pm_and_owner_summary.sql) | Engine-owned pilot PM register and owner-summary delivery ([ADR 0004](docs/decisions/0004-pm-register-and-owner-summary.md)): `pm_items` with asset FK and completion-consistency CHECK, `owner_summary_schedules`, and `owner_summary_deliveries` snapshots. |
| [compose.yaml](compose.yaml) | Local synthetic-data stack: PostgreSQL, Redis, MongoDB, and API on loopback ports, with a local-only dev bootstrap value. |
| [engine/Dockerfile](engine/Dockerfile) | Multi-stage local prototype image build for `factoryboy-api`. |
| [engine/tests/e2e.py](engine/tests/e2e.py) | Stdlib end-to-end checks against the running local stack (sections 1–22, including T3 auth, ticket-list/integrity, directory/QR reads, notification outbox/QR replacement, owner-summary metrics and assembled delivery, notification/escalation configuration, dispatch claim/outcome, escalation scheduler, PM register, and ODK submission ingestion checks). |
| [engine/native/engine/run_tests.ps1](engine/native/engine/run_tests.ps1) | PowerShell script to compile and run the C++ engine test suite. |

These files are present and verified locally as a synthetic-data prototype only; they are not a pilot system.

## Operating the kit now

### Prerequisites observed on this machine (2026-12-29)

- Windows with PowerShell.
- Python 3.9+ (stdlib only; used by `tools/check_repo.py` and `engine/tests/e2e.py`).
- Rust **1.101.0** (`rustc 1.101.0 (4fe83d837 2026-12-22)`, `cargo 1.101.0`) with the default GNU toolchain `stable-x86_64-pc-windows-gnu`, installed under `$env:USERPROFILE\.cargo\bin`.
- MinGW/MSYS2 UCRT64 **g++ 16.2.0** at `C:\msys64\ucrt64\bin` (used by the engine build script; no MSVC is required).
- Docker Desktop **29.7.2** and Docker Compose **v5.5.0** (running; needed for the local PostgreSQL/Redis/MongoDB + API stack).

Do **not** create a `.env` file inside the repository: `tools/check_repo.py` rejects any `.env` or `.env.*` file except `.env.example`, even if it would be git-ignored. Put local settings in your shell/environment or an external secret store. The Compose file supplies its own local-only dev values, including a default `FB_BOOTSTRAP_TOKEN` (`factoryboy-local-bootstrap`) that enables the prototype bootstrap endpoint; override it in your shell for local runs and never treat it as a real credential.

### 1. Check the repository (verified)

From the repository root:

```powershell
python tools/check_repo.py
```

Checks required files, local Markdown links, env hygiene, and a limited secret scan. It must end with `Result: PASS (all checks passed)`.

### 2. Run the C++ engine tests (verified: 10,012 checks, 0 failures)

From the repository root:

```powershell
$env:PSExecutionPolicyPreference = 'Bypass'
powershell -File engine/native/engine/run_tests.ps1
```

Expected tail:

```text
engine_test: 10012 checks, 0 failure(s)
RESULT: PASS
Native engine tests passed.
```

Notes:

- The script compiles `engine.cpp` + `engine_test.cpp` with `g++` into `engine/native/engine/build/` (git-ignored) and runs the binary.
- The execution-policy line only applies to that child PowerShell process; it does not change system policy. Without it, this machine's default Restricted policy blocks `powershell -File`.
- A companion `engine/native/engine/run_tests.sh` exists but was **not executed** in this Windows environment; verify it before relying on it on Linux/macOS.

### 3. Run the Rust workspace tests (verified: 44 passed, 0 failed)

From the repository root:

```powershell
$env:Path = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:Path"
Set-Location engine
cargo test --workspace
```

Expected summary: `44 passed; 0 failed` across `engine-ffi` (7), `core` digest (7), `core` event-time (7), `core` transitions (6), `core` wire types (6), `infra` projection sanitization (1), and `api` config/deployment-mode tests (10).

What this exercises:

- `build.rs` compiles `engine/native/engine/engine.cpp` with the cc crate using `g++` and links it statically into the Rust tests.
- FFI layout tests assert the C ABI struct sizes (32/20 bytes) and field offsets, ABI version, invalid-input handling, exhaustive transition parity with a Rust oracle, output zeroing, and parallel calls.
- The test executables do not require MinGW `libstdc++`/`libgcc` DLLs at runtime.
- `cargo build --workspace` also succeeded during the engine workstream; the Docker image build compiles the release binary with `g++`/`cmake`/`make`.

Return to the repository root afterwards:

```powershell
Set-Location ..
```

### 4. Run the local Docker Compose stack (verified: all 4 services healthy)

From the repository root:

```powershell
docker compose up -d --build
docker compose ps
```

The first image build is slow because it compiles the Rust workspace and the C++ module. When healthy, `docker compose ps` shows `api`, `postgres`, `redis`, and `mongo` as `healthy`, with loopback-only published ports `127.0.0.1:8080`, `5432`, `6379`, and `27017`. The local stack uses PostgreSQL dev trust auth, synthetic data only, prototype bearer-token auth (the API rejects unauthenticated `/v1/*` requests), a local-only dev `FB_BOOTSTRAP_TOKEN` default in `compose.yaml` (injected only when `FB_BOOTSTRAP_TOKEN` is unset), no real secrets, and a non-root API process (uid 10001); do not expose it publicly.

**Deployment mode and first-admin CLI (verified locally 2026-12-31):** `FB_ENV` is `development` (default) or `production`; any other value fails startup. With `FB_ENV=production`, a non-empty `FB_BOOTSTRAP_TOKEN` fails startup and the bootstrap endpoint is always disabled; provision the first platform admin with `docker compose run --rm --no-deps api create-admin <actor_id>` (uses PostgreSQL only; prints `{"actor":...,"token":...}` once — store the token in an approved secret store, never in Git). The bootstrap endpoint returns `403 bootstrap_disabled` in production mode. TLS termination at a reverse proxy is still a deployment requirement (**To verify**).

**Lifecycle action page (verified locally 2026-12-31):** with the stack up, open `http://127.0.0.1:8080/action` in a browser, paste a bearer token, choose a membership, and use the ticket list buttons to submit acknowledge/resolve/verify/still-down/reopen transitions (`event_id = web:{uuid}`). The token stays in the tab's `sessionStorage` and is sent only to the API on the same origin. The page is a pilot bridge (ADR 0005 Proposed), not a production UI.

`docker compose down -v` stops the stack and deletes the synthetic PostgreSQL/MongoDB volumes; use it only when you intend to reset local state. The verification run started from `docker compose down -v` followed by `docker compose up -d --build`, and left the stack running healthy.

### 5. Run the end-to-end tests (verified: 4,304 checks)

With the stack up and healthy, from the repository root:

```powershell
python engine/tests/e2e.py
```

Expected final line:

```text
PASS: 4304 checks passed
```

The script uses synthetic, uniquely generated IDs and defaults to `http://127.0.0.1:8080`. It bootstraps a synthetic admin actor with `FB_BOOTSTRAP_TOKEN` (defaulting to the Compose local-only value `factoryboy-local-bootstrap`) and creates synthetic actors and factory memberships through the admin API. It can be pointed elsewhere with `FB_BASE_URL` and must match the API's rate limit via `FB_RATE_LIMIT_PER_MINUTE` if you change it from the Compose default `120`. Section 10 temporarily stops and restarts the local `redis` and `mongo` Compose services for resilience checks. Section 14 covers the ticket list endpoint, event-time integrity, and source-submission uniqueness. Section 15 covers tenant/factory/asset reads, keyset pagination, authorization/isolation, and exact QR lookup. Section 16 covers the notification outbox foundation (transactional enqueue, dedupe, visibility reads) and asset QR replacement. Section 17 covers the owner-summary ticket metrics read (exact metric values, determinism, empty factories, and strict validation). Section 18 covers notification/escalation configuration (recipient CRUD and conflicts, escalation settings upsert, business-hours replacement, holidays, per-recipient enqueue resolution, isolation, and direct SQL unique-key proofs). Section 19 covers the dispatch claim/outcome interface (atomic claim with lease and takeover, outcome policy with backoff and attempt budget, unaddressed rows never claimable, conflicts on unclaimed rows, and per-state visibility). Section 20 covers the escalation scheduler (one firing per ticket cycle, recipients and empty-recipient rows, claimability through the dispatch interface, disabled settings, missing business hours, holiday exclusion, business-hours window and business-minutes threshold, acknowledgement suppression to `blocked`, stale-row exclusion, and new-cycle re-arming). Section 21 covers the engine-owned PM register (asset-linked create/list/complete, status and overdue filters in the factory timezone, keyset paging, strict validation, conflict on re-completion, authorization) and assembled owner-summary delivery (extended summary PM/delivery/escalation metrics, schedule configuration, cadence worker snapshot generation without duplicates, snapshot-equals-fresh-read, delivery paging, disable behaviour). Section 22 covers the ODK submission ingestion endpoint (auth/scope/role boundaries, strict validation and raw-evidence field rejection, derived `odk:{submission_id}` event ID, idempotent replay, conflict cases, source-reference storage, shared source-submission uniqueness with `POST .../tickets`, and cross-factory behaviour). Section 23 covers production-mode gating (`FB_ENV=production` fail-closed startup, bootstrap `403 bootstrap_disabled` on a second API container, `create-admin` CLI) and the lifecycle action page contract (`GET /action`, `GET /v1/me` scoping, `web:{uuid}` transitions, role and stale-state errors). Section 24 covers reporter attribution for ODK ingestion (admin-managed ingest-service flag, reporter actor resolution and ledger attribution, replay/conflict, unknown/non-operator reporter `400`, non-service `403`). Never point this script at a shared or non-local environment.

### API walkthrough (verified locally)

The following synthetic-data PowerShell walkthrough was run against the local stack on 2026-12-29 with a unique run ID. It bootstraps a local platform admin, creates synthetic actors and factory memberships, and uses bearer tokens to create a tenant, factory, asset, and ticket; replay ticket creation; acknowledge the ticket as the supervisor; read the canonical ticket; and read the derived MongoDB timeline. Request bodies are strict JSON (unknown fields are rejected with `400 invalid_request`).

```powershell
$base = 'http://127.0.0.1:8080'
$run = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds().ToString() + '-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
$bootstrapSecret = if ($env:FB_BOOTSTRAP_TOKEN) { $env:FB_BOOTSTRAP_TOKEN } else { 'factoryboy-local-bootstrap' }

# 1. Bootstrap a local platform admin; the returned token is shown once
$admin = Invoke-RestMethod -Method Post -Uri "$base/v1/auth/bootstrap" -ContentType 'application/json' `
  -Headers @{ Authorization = "Bearer $bootstrapSecret" } -Body (@{ actor_id = "walk-admin-$run" } | ConvertTo-Json)
$adminHeaders = @{ Authorization = "Bearer $($admin.token)" }

# 2. Tenant, factory, asset (201 Created each; platform admin)
$tenant = Invoke-RestMethod -Method Post -Uri "$base/v1/tenants" -Headers $adminHeaders -ContentType 'application/json' `
  -Body (@{ name = "Walkthrough Tenant $run" } | ConvertTo-Json)

$factory = Invoke-RestMethod -Method Post -Uri "$base/v1/tenants/$($tenant.id)/factories" -Headers $adminHeaders -ContentType 'application/json' `
  -Body (@{ name = "Walkthrough Factory $run"; timezone = 'Asia/Kolkata'; language = 'en' } | ConvertTo-Json)

$asset = Invoke-RestMethod -Method Post -Uri "$base/v1/tenants/$($tenant.id)/factories/$($factory.id)/assets" -Headers $adminHeaders -ContentType 'application/json' `
  -Body (@{ name = "Press $run"; description = 'Synthetic demo asset'; line = 'Press Line 1'; location = 'Bay 2'; criticality = 'high'; qr_code = "QR-$run" } | ConvertTo-Json)

# 3. Synthetic operator and supervisor actors, each with a factory membership
$operator = Invoke-RestMethod -Method Post -Uri "$base/v1/actors" -Headers $adminHeaders -ContentType 'application/json' `
  -Body (@{ actor_id = "walk-op-$run" } | ConvertTo-Json)
$opHeaders = @{ Authorization = "Bearer $($operator.token)" }
Invoke-RestMethod -Method Post -Uri "$base/v1/tenants/$($tenant.id)/factories/$($factory.id)/memberships" `
  -Headers $adminHeaders -ContentType 'application/json' `
  -Body (@{ actor_id = "walk-op-$run"; role = 'operator_reporter' } | ConvertTo-Json) | Out-Null

$supervisor = Invoke-RestMethod -Method Post -Uri "$base/v1/actors" -Headers $adminHeaders -ContentType 'application/json' `
  -Body (@{ actor_id = "walk-sup-$run" } | ConvertTo-Json)
$supHeaders = @{ Authorization = "Bearer $($supervisor.token)" }
Invoke-RestMethod -Method Post -Uri "$base/v1/tenants/$($tenant.id)/factories/$($factory.id)/memberships" `
  -Headers $adminHeaders -ContentType 'application/json' `
  -Body (@{ actor_id = "walk-sup-$run"; role = 'supervisor_technician' } | ConvertTo-Json) | Out-Null

# 4. Create ticket in New, cycle 1 as operator (201 Created); actor identity comes from the token
$createdAt = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
$createBody = @{
  event_id = "walk-$run-create"
  asset_id = $asset.id
  occurred_at = $createdAt
  source_submission_id = "odk-sub-$run"
  source_form_version = 'form-v1'
} | ConvertTo-Json
$created = Invoke-RestMethod -Method Post -Uri "$base/v1/tenants/$($tenant.id)/factories/$($factory.id)/tickets" `
  -Headers $opHeaders -ContentType 'application/json' -Body $createBody

# 5. Replay the same event_id + payload with the same token: HTTP 200, replayed=true, Idempotent-Replay: true
$replayResponse = Invoke-WebRequest -UseBasicParsing -Method Post -Uri "$base/v1/tenants/$($tenant.id)/factories/$($factory.id)/tickets" `
  -Headers $opHeaders -ContentType 'application/json' -Body $createBody
$replay = $replayResponse.Content | ConvertFrom-Json

# 6. Acknowledge as supervisor (200 OK; ticket status Acknowledged, version 2)
$ackBody = @{
  event_id = "walk-$run-ack"
  event_type = 'ticket.acknowledged'
  occurred_at = [DateTime]::UtcNow.AddSeconds(5).ToString('yyyy-MM-ddTHH:mm:ssZ')
  expected_status = 'New'
  expected_cycle_no = 1
} | ConvertTo-Json
$acked = Invoke-RestMethod -Method Post -Uri "$base/v1/tenants/$($tenant.id)/factories/$($factory.id)/tickets/$($created.ticket.id)/transitions" `
  -Headers $supHeaders -ContentType 'application/json' -Body $ackBody

# 7. Read canonical ticket snapshot (PostgreSQL) as the operator
$snapshot = Invoke-RestMethod -Method Get -Uri "$base/v1/tenants/$($tenant.id)/factories/$($factory.id)/tickets/$($created.ticket.id)" -Headers $opHeaders

# 8. Read derived timeline (MongoDB projection; allow a moment for outbox projection)
Start-Sleep -Milliseconds 1500
$timeline = Invoke-RestMethod -Method Get -Uri "$base/v1/tenants/$($tenant.id)/factories/$($factory.id)/tickets/$($created.ticket.id)/timeline" -Headers $opHeaders

$created | ConvertTo-Json -Depth 8
"Replay status=$($replayResponse.StatusCode) replayed=$($replay.replayed) Idempotent-Replay=$($replayResponse.Headers['Idempotent-Replay'])"
$acked.ticket | ConvertTo-Json -Depth 8
$snapshot | ConvertTo-Json -Depth 8
$timeline | ConvertTo-Json -Depth 8
```

Illustrative response shapes from that verified local flow (field names and types match the API; IDs and timestamps are placeholders):

```json
{
  "event_id": "walk-example-create",
  "outcome": "applied",
  "replayed": false,
  "ticket": {
    "id": "00000000-0000-0000-0000-000000000001",
    "tenant_id": "00000000-0000-0000-0000-000000000002",
    "factory_id": "00000000-0000-0000-0000-000000000003",
    "asset_id": "00000000-0000-0000-0000-000000000004",
    "status": "New",
    "cycle_no": 1,
    "version": 1,
    "created_at": "2026-12-29T14:09:43Z",
    "updated_at": "2026-12-29T14:09:43Z",
    "cycles": [
      {
        "cycle_no": 1,
        "opened_at": "2026-12-29T14:09:43Z",
        "acknowledged_at": null,
        "resolved_at": null,
        "verified_at": null,
        "ended_at": null,
        "ended_reason": null
      }
    ]
  }
}
```

- **Authentication:** every `/v1/*` request requires `Authorization: Bearer <token>`; missing, unknown, or revoked tokens return `401 unauthenticated`. `POST /v1/auth/bootstrap` uses the local `FB_BOOTSTRAP_TOKEN` value as the bearer secret (returns `403 bootstrap_disabled` when unset) and issues/rotates an admin token. Admin endpoints (`/v1/tenants`, `/v1/actors`, tokens, memberships, factories, assets) require a platform-admin token; lifecycle endpoints require a factory membership; reads require a membership or platform admin.
- **Actor identity:** lifecycle requests derive `actor_id` from the token. The optional body `actor_id` must match the token actor (`403 forbidden` otherwise); the optional `actor_role` must be a role the actor holds in that factory (`403 forbidden` otherwise), and is required with `400 invalid_request` when the actor holds multiple roles. The ledger records the token actor and resolved role.
- **Replay:** HTTP `200`, `Idempotent-Replay: true`, body has `"replayed": true` and the same recorded `ticket` snapshot. Same `event_id` with a different payload digest returns `409 event_id_conflict` with no mutation; because the digest includes the actor and role, replaying the same `event_id` with a different actor token is also a conflict.
- **Source submission uniqueness:** within one factory, an applied `ticket.created` event may reference a given `source_submission_id` only once. Reusing that source reference with a new `event_id` returns `409 source_submission_conflict` with no ticket, ledger, or outbox row; the same `event_id` still replays or conflicts by payload digest as above, and another factory may reuse the reference.
- **Event-time integrity:** `occurred_at` more than 300 seconds after server receive time returns `400 invalid_request` on creation and transitions. Lifecycle transitions must also use an `occurred_at` at or after the latest timestamp already recorded in the current cycle (equality allowed). Invalid timestamps are not ledgered; domain state rejections such as `stale_ticket_state` still take precedence over the timestamp ordering check.
- **Applied transition:** first apply and replay both return `200`; the envelope is `{event_id, outcome:"applied", replayed, ticket}`. The `ticket` snapshot shows `status`, `cycle_no`, `version`, and all `cycles` with `cycle_no`, `opened_at`, `acknowledged_at`, `resolved_at`, `verified_at`, `ended_at`, `ended_reason`. Rejected transitions on an existing ticket return their recorded error status with `Idempotent-Replay: true` on replay.
- **Ticket read:** `GET .../tickets/{ticket_id}` returns the bare ticket snapshot (no `outcome`/`replayed` envelope).
- **Ticket list:** `GET .../tickets` returns `{tickets:[...], next_cursor}` for the factory (missing factory is `404 not_found`; factory membership or platform admin required). Query parameters: `status` (one of `New`, `Acknowledged`, `Resolved`, `Verified`, `Reopened`; `Closed` is rejected), `asset_id` (UUID), `limit` (`1`–`100`, default `50`), and opaque `cursor` from a previous `next_cursor`; unknown or invalid parameters return `400 invalid_request`. Results are ordered by `created_at DESC, id DESC`; each summary carries `id`, `tenant_id`, `factory_id`, `asset_id`, `status`, `cycle_no`, `version`, `created_at`, and `updated_at` without cycle history.
- **Timeline read:** `GET .../tickets/{ticket_id}/timeline` returns `{"ticket_id":"...","derived":true,"events":[...]}`; each event has `event_id`, `tenant_id`, `factory_id`, `ticket_id`, `cycle_no`, `event_type`, `actor_id`, `actor_role`, `occurred_at`, `recorded_at`, `reason`, `source_submission_id`, `source_form_version`, `schema_version`, and `derived: true`. It is derived and may lag briefly after a command; if MongoDB is unavailable it returns `503 dependency_unavailable`.
- **Errors:** all errors use `{"error":{"code","message","details":{...}}}`. Common codes: `invalid_request` (400), `unauthenticated` (401), `forbidden` / `bootstrap_disabled` / `role_not_allowed` (403), `not_found` (404), `actor_exists` / `qr_code_conflict` / `event_id_conflict` / `source_submission_conflict` / `stale_ticket_state` (409), `invalid_transition` (422), `rate_limited` (429 with `Retry-After`), `dependency_unavailable` (503), `internal_error` (500). The full contract is in [docs/architecture.md](docs/architecture.md#engine-service-vertical-slice-implemented-locally-verified-locally).

### Troubleshooting the kit

| Symptom | Cause / fix |
| --- | --- |
| `powershell -File ...` blocked by execution policy | Prefix the command with `$env:PSExecutionPolicyPreference = 'Bypass'` as shown above. |
| `rustc`/`cargo` not found | Prepend `$env:USERPROFILE\.cargo\bin` to `$env:Path` (new shell sessions may not have picked it up after installation). |
| `g++` not found or wrong toolchain linked | Prepend `C:\msys64\ucrt64\bin` to `$env:Path`; the host Rust target is `x86_64-pc-windows-gnu`. |
| Compose services not healthy or port bind fails | Confirm Docker Desktop is running and loopback ports `8080`, `5432`, `6379`, `27017` are free; `docker compose ps` shows health; rebuild with `docker compose up -d --build`. |
| `python tools/check_repo.py` reports an `.env` file | Remove the local `.env` from inside the repo; use shell environment variables instead. |
| `401 unauthenticated` or `403 forbidden` | Missing/invalid/revoked token, no factory membership, spoofed `actor_id`, or unheld `actor_role`. Bootstrap a local admin with `FB_BOOTSTRAP_TOKEN` (Compose default is local-only) and assign memberships via `POST /v1/tenants/{tenant_id}/factories/{factory_id}/memberships`. |
| `.env.*`/`target` noise in scans | The checker already skips `.git` and Rust `target` build-output directories. |

### What is not built yet

There is **no** pilot product, production auth/identity provider (only local prototype bearer tokens with factory memberships, accepted for the pilot with hardening per [ADR 0003](docs/decisions/0003-pilot-decisions.md); production-mode `FB_ENV` fail-closed gating and the `create-admin` CLI are implemented and verified locally, while TLS at a reverse proxy, secret-manager deployment, and identity/SSO/MFA remain **To verify**), ODK Central deployment/integration or a deployed n8n workflow (the ODK form artifacts are built, statically validated offline, and uploaded/published and exercised on a local self-hosted ODK Central instance, and the ODK→engine n8n forwarding workflow is built and tested locally against a mock Central endpoint, a local self-hosted ODK Central instance, and the local engine, but no production ODK Central or n8n instance is deployed or integrated, the forms are not device-tested or published to a deployed Central, and no n8n workflow is deployed or activated), a production lifecycle UI (only the minimal engine-served `/action` page is built and verified locally as a pilot bridge, [ADR 0005](docs/decisions/0005-lifecycle-action-and-reporter-attribution.md) Proposed), Baserow UI/config, the notification dispatcher/WhatsApp n8n workflow, or WhatsApp delivery (the engine-side notification outbox with recipient configuration, the dispatch claim/outcome lease interface, and the escalation scheduler are implemented and verified locally, but no n8n workflow polls the claim endpoint and no message is sent), outbound owner-summary delivery (the engine-owned PM register, extended metrics read, cadence schedule, and persisted summary snapshots are implemented and verified locally, but no summary is sent to an owner), AI triage, production deployment, or production backup/restore (a local drill is implemented and verified; target-deployment encryption, schedule, and restore test remain **To verify**). Those remain Proposed or To verify (verification register T1-T10, T3 production identity/TLS and deployed interfaces, T17, and the ADR 0003 hardening/n8n items). Do not rely on guessed commands for them. The implemented local slice ends at the Rust API / PostgreSQL / Redis / MongoDB boundary.

## Engine vertical slice (implemented locally)

**Implemented locally as a synthetic-data prototype on localhost; verified locally on 2026-12-29 (see [Local verification record](#local-verification-record-2026-12-29)).** Ownership and no-dual-write rules remain proposed in [ADR 0002](docs/decisions/0002-engine-service.md); full contract and error codes are in [docs/architecture.md](docs/architecture.md#engine-service-vertical-slice-implemented-locally-verified-locally).

- **C++ transition rule module** — implemented and tested. ABI v1, pure functions, fixed-width integers, no STL/alloc/exceptions/RTTI across the boundary, no I/O/clock/IDs. Checks in order: output zeroing → null/ABI/input validation → expected-vs-current state → structural transition → role. Returns `ALLOWED`, `INVALID_INPUT`, `STALE_STATE`, `INVALID_TRANSITION`, or `ROLE_NOT_ALLOWED`, plus next status/cycle/reason on success; 10,012 native checks pass.
- **Rust core** — implemented and tested. Domain types with exact wire strings (`New`, `Acknowledged`, `Resolved`, `Verified`, `Reopened`; never `Closed`), transition evaluation wrapper, event-time validation (300-second future-skew cap and current-cycle monotonicity), and canonical SHA-256 payload digest (`occurred_at` normalized to UTC RFC 3339, offsets equivalent, `event_id` excluded).
- **Rust API** — implemented locally. Axum service with `GET /healthz`, `GET /readyz`, `GET /action` (static lifecycle action page), `GET /v1/me` (authenticated caller identity and own memberships), `POST /v1/auth/bootstrap`, `POST /v1/actors`, `POST /v1/actors/{actor_id}/tokens/rotate`, `POST /v1/actors/{actor_id}/tokens/revoke`, `GET /v1/actors/{actor_id}/memberships`, `POST/DELETE /v1/actors/{actor_id}/ingest-service` (admin-only ingest-service flag), `GET /v1/tenants`, `POST /v1/tenants`, `GET /v1/tenants/{tenant_id}`, `GET /v1/tenants/{tenant_id}/factories`, `POST /v1/tenants/{tenant_id}/factories`, `GET /v1/tenants/{tenant_id}/factories/{factory_id}`, `POST .../memberships`, `DELETE .../memberships/{actor_id}/{role}`, `GET .../assets` (keyset-paginated list), `POST .../assets`, `GET .../assets/{asset_id}`, `GET .../assets/by-qr?qr_code=...`, `PATCH .../assets/{asset_id}` (admin-only QR replacement), `GET .../notifications` (notification outbox visibility), `GET .../reports/summary` (owner-summary metrics including PM and delivery/escalation counts), `GET/PUT .../reports/summary/schedule`, `GET .../reports/summary/deliveries`, `POST/GET .../pm-items`, `POST .../pm-items/{pm_item_id}/complete`, `GET .../notifications/recipients`, `POST .../notifications/recipients`, `DELETE .../notifications/recipients/{recipient_id}`, `GET/PUT .../escalation-settings`, `GET/PUT .../business-hours`, `GET/POST .../holidays`, `DELETE .../holidays/{holiday_date}`, `POST .../notifications/claim` (dispatch lease claim), `POST .../notifications/{outbox_id}/outcome` (dispatch outcome), `GET .../tickets` (keyset-paginated list with strict filters), `POST .../tickets`, `POST .../tickets/{ticket_id}/transitions`, `GET .../tickets/{ticket_id}`, `GET .../timeline`, and `POST .../ingest/odk/submissions` (ODK submission ingestion for n8n-forwarded references, with optional `reporter` attribution for admin-flagged ingest-service actors). Every `/v1/*` request requires a bearer token; bootstrap is gated by the optional local `FB_BOOTSTRAP_TOKEN` secret and is always disabled when `FB_ENV=production`; the operator CLI `factoryboy-api create-admin <actor_id>` provisions the first platform admin against PostgreSQL. Strict JSON and query validation; transactional replay/conflict handling via PostgreSQL `event_ledger` with event-time and source-submission checks; Redis fixed-window rate limit and applied-event cache with fail-open; MongoDB timeline worker; the escalation scheduler worker (`FB_ESCALATION_POLL_MS`); and the owner-summary cadence worker (`FB_SUMMARY_POLL_MS`).
- **PostgreSQL** — implemented locally. Migrations create scoped tenants/factories/assets, tickets/cycles with composite tenant/factory constraints, append-only `event_ledger` (`event_id` PK, payload digest, recorded result, applied/rejected outcome, rejection code) enforced by DB trigger plus composite cycle FK, transactional `projection_outbox`, (T3) `actors`, `actor_tokens` (SHA-256 hashes only), and `factory_memberships` (per-factory roles with composite factory FK), plus directory/ticket-list keyset indexes, ticket/cycle timestamp CHECK constraints, the partial unique index on creation `source_submission_id`, the transactional `notification_outbox` (pending rows with an `(event_id, purpose, recipient)` dedupe key and dispatch lease/attempt columns; escalation rows reference a firing instead of a ledger event with a partial unique index per firing/recipient), the engine-owned notification/escalation configuration tables (`notification_recipients`, `escalation_settings`, `business_hours`, `factory_holidays`), `escalation_firings` (one row per ticket/cycle), and the pilot PM/owner-summary tables (`pm_items` with asset composite FK and completion-consistency CHECK, `owner_summary_schedules`, and immutable `owner_summary_deliveries` snapshots), and `ingest_service_actors` (actors allowed to attribute ODK-forwarded tickets to a different reporter actor; ADR 0005). QR lookup uses the existing per-factory `UNIQUE (tenant_id, factory_id, qr_code)` constraint.
- **Redis** — implemented locally as ephemeral only: fixed 60-second window counters (per-tenant scope from `/v1/tenants/{uuid}` paths, else `global`; default 120/minute; Lua `INCR` + first-hit `EXPIRE`) and a digest-checked applied-event cache (default TTL 300s); no locks; fails open on errors.
- **MongoDB** — implemented locally as a derived, rebuildable `ticket_events` collection fed asynchronously from PostgreSQL `projection_outbox`; per-row isolated worker with `FOR UPDATE SKIP LOCKED`, idempotent `$setOnInsert` upsert by `_id = event_id`, sanitized error categories, and millisecond-precision BSON date timestamps. Never used for transitions, authorization, or idempotency.
- **Docker Compose** — implemented locally. Local-only synthetic-data stack with PostgreSQL, Redis, MongoDB, and the API; `FB_ENV` defaults to `development`; prototype bearer-token auth with a local-only dev bootstrap default (injected only when `FB_BOOTSTRAP_TOKEN` is unset); loopback ports only; dev-only PostgreSQL trust authentication; no real secrets in the repo.

The slice proves the canonical workflow end to end locally on synthetic data. It is still **not** a pilot system: no production auth/identity provider, production UI (only the minimal `/action` pilot bridge), ODK/Baserow/n8n/WhatsApp integration, n8n/WhatsApp dispatch execution, outbound owner-summary delivery, or customer data.

## Local verification record (2026-12-29)

This section records what was actually run locally on 2026-12-29 and what was observed; the addenda below record local runs on 2026-12-30 and 2026-12-31. **This is local synthetic prototype verification only**: it is not pilot validation, not independent validation, and does not validate pilot integrations, vendor licences/pricing, production auth/security, hosting, backup/restore, legal/DPDP obligations, or the commercial hypothesis. Referenced by the verification register in [docs/architecture.md](docs/architecture.md#integration-verification-register) and [ADR 0002](docs/decisions/0002-engine-service.md) as `Verified locally`.

Environment:

- Windows with PowerShell; Python 3.9+ (stdlib only).
- Rust `1.101.0` (GNU toolchain `x86_64-pc-windows-gnu`) and MSYS2 UCRT64 `g++ 16.2.0`.
- Docker `29.7.2` and Docker Compose `v5.5.0` (Docker Desktop running).

Commands and outcomes:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| C++ engine tests | `$env:PSExecutionPolicyPreference = 'Bypass'; powershell -File engine/native/engine/run_tests.ps1` | PASS — `10012 checks, 0 failure(s)` |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `27 passed; 0 failed` (`core` 19 = 7 digest + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Rust workspace build | From `engine`: `cargo build --workspace` (recorded during engine implementation workstream) | PASS |
| Compose stack | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`) after the T3 auth rebuild; loopback ports `127.0.0.1:8080/5432/6379/27017`; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `1673 checks passed`, sections 1–13 |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 139 local links checked in 10 Markdown files; env hygiene; 56 text files scanned |
| API walkthrough | Updated synthetic PowerShell walkthrough: admin bootstrap, synthetic actors/memberships, tenant/factory/asset/ticket create, create replay, supervisor acknowledge, ticket GET, timeline GET against the running local stack | PASS — `201`/`200`/`200 Idempotent-Replay: true`, version 2 after acknowledge, derived timeline returned two events after projection delay |

Local e2e coverage (sections 1–13): health/readiness; tenant/factory/asset creation with conflicts and validation; ticket creation, replay, and payload-digest conflict; happy path plus replay of an old acknowledgement; full lifecycle with domain rejections, ledger replay, and multi-cycle history; tenant/factory scoping and 404/400 behavior; PostgreSQL invariants via `psql`; MongoDB timeline projection and idempotency; Redis fixed-window rate limiting; Redis fail-open plus MongoDB outage catch-up and poison outbox-row isolation; concurrent duplicate `event_id` (simultaneous identical creation, identical transition, and distinct legal transitions from the same state); append-only event ledger trigger plus composite cycle FK proofs; and T3 prototype authentication/authorization: `/v1/*` requires a bearer token (`401`), bootstrap secret rejection, non-admin denial (`403`), membership-gated lifecycle creation/transitions and reads, token-derived ledger actor/role, same-actor replay vs different-actor conflict, spoofed `actor_id` and unheld `actor_role` rejection, membership removal/assignment, token rotation/revocation, SHA-256-only token storage, and explicit multi-role selection.

T3 prototype auth (Verified locally, 2026-12-29): PostgreSQL migration `202612290002_auth.sql` adds `actors`, `actor_tokens`, and `factory_memberships`; opaque tokens (`fb_` + 64 hex) are stored only as SHA-256 hashes and returned once; platform-admin endpoints manage tenants, factories, assets, actors, tokens, and memberships; lifecycle endpoints require a factory membership, derive `actor_id` from the token, and accept optional `actor_id`/`actor_role` body fields only as matching assertion/role selector; reads require membership or platform admin. This is **local prototype auth only**: no production identity provider, session/SSO/MFA, TLS, or production role-governance mapping; the Compose bootstrap default is a local-only dev value. Production auth/identity remains **To verify** (T3 production scope).

Image tags observed locally (with registry digests as observed on 2026-12-29; not production pinning):

| Image | Tag | Observed digest |
| --- | --- | --- |
| PostgreSQL | `postgres:17-alpine` | `sha256:84962f84a57fd2e6333de040999ad81cb6497e10bbf428579955fec06c5db325` |
| Redis | `redis:7-alpine` | `sha256:7f7d30b7fdd09467bac58198a1f166dd69789d348d4fe859cccb20e0cf287fbe` |
| MongoDB | `mongo:8.0` | `sha256:409c6c0c62512e19f2b24460e17d5114ed147d555ef4b782d72c902cb816c81c` |
| Rust builder | `rust:1.101.0-bookworm` | `sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19` |
| Runtime base | `debian:bookworm-slim` | `sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c` |
| Built local image | `factoryboy-api` (built from `engine/Dockerfile`, not pushed) | local build only |

Resolved Rust crate versions recorded from `engine/Cargo.lock`: `sqlx 0.9.1` (`runtime-tokio`, `postgres`, `macros`, `migrate`, `uuid`, `chrono`, `json`, `tls-none`), `redis 1.8.6` (`tokio-comp`, `script`; adds `sha1_smol 1.0.1`), `mongodb 3.11.0` (`default-features = false`; `bson-3`, `compat-3-3-0`, `rustls-tls`) with `bson 3.1.0`, `axum 0.8.9`, `tokio 1.55.1`, `tower 0.5.3`, `hyper 1.13.1`, `http 1.6.0`, `serde 1.0.230`, `serde_json 1.0.157`, `chrono 0.4.46`, `uuid 1.30.0`, `tracing 0.1.45`, `tracing-subscriber 0.3.24`; transitive `aws-lc-sys 0.48.0`, `aws-lc-rs 1.20.0`, `ring 0.17.14`.

Local stack facts: Compose sets dev-only PostgreSQL trust authentication (`POSTGRES_HOST_AUTH_METHOD=trust`), no real secrets, and a local-only dev `FB_BOOTSTRAP_TOKEN` default (`factoryboy-local-bootstrap`) that enables `POST /v1/auth/bootstrap`; all host ports are bound to `127.0.0.1`; the API container runs as non-root uid/gid `10001`; the container healthcheck runs `/app/factoryboy-api healthcheck`. The local API uses prototype bearer-token auth with hashed tokens and per-factory memberships; it has no production authentication or identity provider, and the bootstrap default is not a real credential. `bootstrap_disabled` (403 when `FB_BOOTSTRAP_TOKEN` is unset) is implemented but not exercised by the Compose e2e run because Compose sets the dev default.

### Ticketing read and integrity addendum (2026-12-30)

A second local increment added the ticket-list read API and ticketing integrity hardening. It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); migration `202612300001_ticketing` applied with 0 pre-existing row violations; loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `1921 checks passed`, sections 1–14 |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 140 local links checked in 10 Markdown files; env hygiene; 59 text files scanned |

Addendum coverage: section 14 exercises the ticket list endpoint (empty shape, ordering, keyset pagination including `limit=1`, status/asset/combined filters, strict invalid query/cursor handling, membership/admin authorization, factory isolation, and unknown-factory `404`), event-time rules (future-skew and current-cycle ordering rejection, equality allowed, no ledger row or state mutation, and replay precedence), source-submission uniqueness (sequential and concurrent conflicts, same-event replay/conflict, and cross-factory reuse), and the new PostgreSQL CHECK constraints and unique index. Migration `202612300001_ticketing.sql` adds `tickets_updated_after_created`, cycle timestamp ordering CHECK constraints, `event_ledger_creation_source_uidx`, and ticket-list indexes; pre-migration local data was checked for duplicate creation source references and non-monotonic timestamps (0 violations).

### Directory read API addendum (2026-12-30)

A third local increment added read endpoints for tenants, factories, and assets plus exact QR lookup. It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); migration `202612300002_directory_reads` applied; loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `2282 checks passed`, sections 1–15 |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 141 local links checked in 10 Markdown files; env hygiene; 60 text files scanned |

Addendum coverage: section 15 exercises `GET /v1/tenants` and `GET /v1/tenants/{tenant_id}` (admin-only, keyset pagination including cursor follow-up, strict limit/cursor/unknown-parameter validation, unknown-tenant `404`), factory list/detail reads (admin-only list with keyset pagination and tenant isolation; detail allowed to factory members or admin; unknown/wrong-tenant `404`; non-member `403`), asset list/detail reads (membership/admin authorization, keyset pagination with `limit=2` follow-up, cross-factory and cross-tenant `404`, strict query validation), and QR lookup (`by-qr?qr_code=...` exact case-sensitive match within the factory, query trimming, same QR resolvable in two factories, missing/empty/whitespace/overlong/unknown-parameter `400`, unknown QR/factory `404`), plus membership/admin access checks and existence of the three directory keyset indexes in PostgreSQL. Migration `202612300002_directory_reads.sql` adds `idx_tenants_created`, `idx_factories_tenant_created`, and `idx_assets_factory_created`.

### Notification outbox and QR replacement addendum (2026-12-30)

A fourth local increment added the notification outbox foundation (transactional enqueue plus visibility reads) and the admin-only asset QR replacement path. It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); migration `202612300003_notification_outbox` applied; loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `2470 checks passed`, sections 1–16 |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 142 local links checked in 10 Markdown files; env hygiene; 61 text files scanned |

Addendum coverage: section 16 exercises the notification outbox foundation — one `ticket.new` row enqueued in the same transaction as ticket creation (with full record shape, `pending` state, unresolved recipient, and zero attempts), replay creating no second row, ledgered rejections and acknowledge/resolve creating no rows, `ticket.still_down` enqueuing one `ticket.reopened` row for the new cycle, keyset pagination/ordering and `state`/`ticket_id` filters with strict invalid-parameter handling on `GET .../notifications`, membership/admin authorization with non-member `403` and unknown-factory/tenant `404`, and database proofs (dedupe key rejects duplicates, rows require a ledgered event, state CHECK rejects unknown values, indexes exist). It also exercises `PATCH .../assets/{asset_id}` QR replacement (stable asset `id`/`created_at`, old QR stops resolving, replacement QR resolves, idempotent re-apply, input trimming, `409 qr_code_conflict` on a duplicate, missing/empty/overlong/unknown-field `400`, non-admin `403`, unknown/cross-factory `404`), and confirms ticket creation still works against the replaced asset. Migration `202612300003_notification_outbox.sql` adds `notification_outbox` with the `(event_id, purpose, recipient)` unique dedupe key, dispatch states, attempt/next-attempt/last-error columns, and ledger/ticket/cycle foreign keys. Dispatch, recipient resolution, retry execution, and escalation enqueueing are **not built** and remain **To verify**.

### Owner-summary metrics read addendum (2026-12-30)

A fifth local increment added the owner-summary ticket metrics read. It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `2583 checks passed`, sections 1–17 |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 148 local links checked in 11 Markdown files (includes the local-only SUUSERREADME); env hygiene; 62 text files scanned |

Addendum coverage: section 17 builds a mixed fixture (a verified ticket, an acknowledged→resolved→Still Down ticket with an unacknowledged cycle 2, a `New` ticket, a second ticket on a repeat asset, and an acknowledged ticket awaiting resolution) and asserts the **exact** report object: acknowledgement count/median (3 / 30s) and unacknowledged cycles (3), resolution count/median (2 / 105s), open count/median age/oldest age (4 / 245s / 390s) with per-status splits, closed count (1), and repeat breakdowns across tickets and cycles on shared assets (3 cycles / 3 tickets / 2 assets). It also asserts a repeat call returns an identical body (determinism), the default `as_of` (server now) keeps counts/medians stable with a window length equal to `lookback_days`, an empty factory returns zero counts with null medians and a fixed shape, membership/admin authorization with non-member `403` and unknown-factory/tenant `404`, and strict validation (missing/zero/over-max/non-integer `lookback_days`, `as_of` without a timezone offset, garbage `as_of`, unknown parameters). All aggregation is done in PostgreSQL (`percentile_cont`); nothing is buffered in application memory and nothing is cached in Redis.

### Local backup/restore drill addendum (2026-12-30)

A sixth local increment added `tools/backup_drill.py` and a verified local restore procedure. It was run against the existing synthetic-data stack on 2026-12-30:

| Check | Command (repository root) | Result |
| --- | --- | --- |
| Backup/restore drill | `python tools/backup_drill.py` | PASS — 26 checks: read-only pre-flight; `pg_dump` (973,245 bytes) to git-ignored `backups/`; restore into a disposable `postgres:17-alpine` scratch container (no host port, removed afterwards); row counts for all 12 tables match (88 tenants, 109 factories, 133 assets, 135 tickets, 182 cycles, 486 ledger rows, 422 projection rows, 113 notification rows, 100 actors, 190 tokens, 193 memberships, 5 migrations); schema objects match (12 tables, 31 indexes, 2 triggers, 25 CHECK constraints); `event_ledger` and ticket-state fingerprints match; append-only ledger trigger and cycle timestamp CHECK constraint reject violations on the restored copy |
| Stack unharmed after the drill | `python engine/tests/e2e.py`; `docker compose ps` | PASS — `2583 checks passed`, sections 1–17; the running `postgres` service was untouched throughout |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (no engine code changed in this increment) |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 152 local links checked in 11 Markdown files (includes the local-only SUUSERREADME); env hygiene; 65 text files scanned |

Drill details: the running stack is never written to (the only source interaction is a read-only `pg_dump`); the scratch container is name-pinned (`factoryboy-restore-drill`), started without a host port, and force-removed in a `finally` path so a failed drill never leaves it behind; restores run with `ON_ERROR_STOP=1`; proofs of the append-only trigger and CHECK constraints run only on the disposable restored copy. `--backup-only` writes a dump without the restore step. Production backup location, encryption, schedule, retention, and a restore test on the target deployment remain **To verify**.

### Notification and escalation configuration addendum (2026-12-30)

A seventh local increment recorded the owner's pilot decisions in [ADR 0003](docs/decisions/0003-pilot-decisions.md) (claim-endpoint dispatch interface, engine-owned notification/escalation configuration, engine-internal escalation scheduler, hardened bearer-token pilot auth) and implemented the configuration foundation: migration `202612300004_notification_config.sql`, admin API endpoints for recipients / escalation settings / business hours / holidays, scoped reads, and per-recipient recipient resolution inside the ticket transaction. It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); migration `202612300004_notification_config` applied; loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `2990 checks passed`, sections 1–18 |
| Backup/restore drill (updated table list) | `python tools/backup_drill.py` | PASS — 30 checks: all 16 tables' row counts match (including the four new configuration tables: 8 `notification_recipients`, 2 `escalation_settings`, 10 `business_hours`, 2 `factory_holidays`); schema objects match (16 tables, 37 indexes, 2 triggers, 37 CHECK constraints); fingerprints match; constraint proofs fire on the restored copy; scratch container removed |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 183 local links checked in 12 Markdown files (includes the local-only SUUSERREADME); env hygiene; 67 text files scanned |

Addendum coverage: section 18 exercises recipient configuration (creation with full record shape and `whatsapp` channel, per-purpose uniqueness with `409 recipient_conflict` on duplicates while the same destination may serve a different purpose, `400` on bad purpose/blank destination/missing or unknown fields, admin-only writes with `403` for members, unknown-factory `404`, ordered listing, member/non-member read authorization, factory isolation, deletion with idempotent `404` on repeat), escalation settings (`404` until configured, upsert creating then updating in place with a bumped `updated_at`, persisted reads, `400` on out-of-range/non-integer threshold and missing/unknown fields, non-admin `403`, unknown-factory `404`), business hours (full-set replacement, ordered echo and persistence, clear-to-empty and restore, `400` on day 0/8, start 1440, end 0/1441, empty/reversed windows, duplicate weekdays, missing `entries`, non-admin `403`, unknown-factory `404`), holidays (creation with note, `409 holiday_conflict` on duplicate dates, `400` on impossible/wrong-format/missing dates and overlong notes, date-ordered listing, deletion with `404` on repeat and `400` on malformed path dates, factory isolation), direct SQL proofs that the recipient unique index and escalation-settings primary key reject duplicates, and recipient resolution at enqueue (ticket creation in a configured factory writes one `ticket.new` outbox row per active recipient with `pending` state and zero attempts, replay adds no rows, Still Down writes one `ticket.reopened` row for the new cycle with its own purpose's recipient, and an unconfigured factory keeps a single null-recipient row). Enqueue resolution reads active recipients inside the ticket transaction, so configuration and enqueue are consistent. Dispatch claim/outcome endpoints and the escalation scheduler are **not built** and remain **To verify** ([ADR 0003](docs/decisions/0003-pilot-decisions.md) decisions 1 and 3). Three issues were caught and fixed during this increment before the passing runs: a Rust type-annotation compile error in the business-hours validation, an e2e section-18 timestamp fixture dated beyond the 300-second future-skew cap (rejected as `400 invalid_request` until the offsets were corrected), and a backup-drill readiness race — the scratch container's socket-based `pg_isready` could report ready against the `postgres` image's temporary init server, which then shut down for the real server (`the database system is shutting down` / missing socket); the drill now waits for the final server over TCP with two consecutive probes, its table list was extended to the four new configuration tables, and the re-run passed with 30 checks.

### Notification dispatch claim/outcome addendum (2026-12-30)

An eighth local increment implemented the notification dispatch claim/outcome interface from [ADR 0003](docs/decisions/0003-pilot-decisions.md) decision 1. No migration was needed (the outbox schema already carried dispatch states, attempt counts, `next_attempt_at`, and last-error columns). It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); no new migration; loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `3196 checks passed`, sections 1–19 |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 190 local links checked in 12 Markdown files (includes the local-only SUUSERREADME); env hygiene; 70 text files scanned |

Addendum coverage: section 19 exercises `POST .../notifications/claim` (admin-only; atomic oldest-first `FOR UPDATE SKIP LOCKED` claim; claim-size and lease bounds with `400` on out-of-range/missing/unknown fields; leases recorded and rows hidden from concurrent claims until lease expiry; expired-lease takeover incrementing `attempt_count`; rows with `next_attempt_at` in the future or terminal states never claimed; empty-recipient rows never claimable) and `POST .../notifications/{outbox_id}/outcome` (`sent`, `retry`, `failed_permanent`; `sent` rejects an error field; retry sets the 60-second backoff and `retry_scheduled`; retry exhaustion at the 5-attempt budget becomes `failed_permanent`; sanitized error text bounded to 1–500 characters with control characters rejected; `409 dispatch_conflict` on rows that are not currently leased; per-state visibility through `GET .../notifications`; non-member/non-admin denial and factory isolation). A bug was caught during this increment: the retry SQL initially wrote the outcome word `retry` into `state`, which violates the outbox state CHECK constraint (`500`); it now maps `retry` to `retry_scheduled` and exhausted retries to `failed_permanent` in SQL. The n8n polling workflow and WhatsApp provider path are **not built** and remain **To verify**; escalation scheduler work remains for B3.

### Escalation scheduler addendum (2026-12-30)

A ninth local increment implemented the engine-internal escalation scheduler from [ADR 0003](docs/decisions/0003-pilot-decisions.md) decision 3: migration `202612300005_escalation_scheduler.sql`, the scheduler worker `engine/crates/infra/src/escalation.rs` spawned by the API (`FB_ESCALATION_POLL_MS`, default 60000 ms, 500 ms in Compose), outbox `escalation` rows referencing a firing event, acknowledgement suppression to `blocked`, and claim-time exclusion of stale escalation rows. It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); migration `202612300005_escalation_scheduler` applied; loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `3349 checks passed`, sections 1–20 |
| Backup/restore drill (updated table list) | `python tools/backup_drill.py` | PASS — 31 checks: all 17 tables' row counts match (including new `escalation_firings`); schema objects match (17 tables, 41 indexes, 2 triggers, 39 CHECK constraints); fingerprints match; constraint proofs fire on the restored copy; scratch container removed |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 198 local links checked in 12 Markdown files (includes the local-only SUUSERREADME); env hygiene; 73 text files scanned |

Addendum coverage: section 20 exercises the escalation scheduler end to end — a due cycle fans out to both configured `escalation` recipients (one `pending` outbox row each, carrying the firing event id as `event_id`, cycle number, and zero attempts), repeated scheduler polls keep one `escalation_firings` row and the same outbox row count, both rows are claimable through the dispatch claim endpoint and can be closed with `sent`, database constraints reject duplicate firings and mixed or missing source references, a factory with no escalation recipient keeps one visible empty-recipient row that is never claimable, disabled settings never fire, no configured business hours never fire until hours are added, a holiday on the factory-local current date suppresses evaluation until removed, a threshold above elapsed business minutes waits until lowered, "now" must fall inside a business-hour window, business minutes exclude non-business days (threshold measured over overlaps only), acknowledging a cycle marks its queued escalation row `blocked` and it is never claimed or re-fired, and a new cycle re-arms escalation exactly once while an earlier acknowledged cycle stays unescalated. Evaluation excludes invalid timezones by joining `pg_timezone_names`. The n8n polling workflow and WhatsApp provider path remain **not built** and **To verify**.

### PM register and assembled owner-summary delivery addendum (2026-12-30)

A tenth local increment recorded [ADR 0004](docs/decisions/0004-pm-register-and-owner-summary.md) (engine-owned PM register and owner-summary cadence/delivery snapshots for the pilot) and implemented it: migration `202612300006_pm_and_owner_summary.sql`, PM endpoints, the extended report summary, schedule configuration, and the cadence worker `engine/crates/infra/src/owner_summary.rs` spawned by the API (`FB_SUMMARY_POLL_MS`, default 60000 ms, 500 ms in Compose). The escalation scheduler default was also corrected from 5000 ms to the documented 60000 ms. It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); migration `202612300006_pm_and_owner_summary` applied; loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `3756 checks passed`, sections 1–21 |
| Backup/restore drill (updated table list) | `python tools/backup_drill.py` | PASS — 34 checks; dump restored into disposable scratch PostgreSQL; 20 tables, 48 indexes, 2 triggers, 50 CHECK constraints verified; scratch container removed |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 231 local links checked in 13 Markdown files (includes the local-only SUUSERREADME); env hygiene; 77 text files scanned |

Addendum coverage: section 21 exercises the PM register (admin-only create with asset linkage, strict validation of description/due date/note/unknown fields, lists with status `not_done`/`done`/`overdue` and asset filters, overdue evaluated in the factory timezone, keyset pagination, member/admin read authorization and non-member `403`, unknown factory/asset `404`; completion with date/by/optional note replacement, `409 pm_item_conflict` on re-completion, validation and role failures leaving state unchanged), the extended report summary (exact `pm_overdue` count and oldest days, `pm_completion` counts and rates for two lookback windows, zero delivery/escalation counts on an empty outbox), and assembled owner-summary delivery (schedule `404` before configuration, admin-only upsert with range/type/unknown-field validation and member/scoped reads, upsert preserving `last_generated_at`, the worker generating exactly one immutable snapshot per due period and none within the cadence or while disabled, snapshot equality with a fresh read at the same `as_of`, delivery paging and authorization). Two issues were caught and fixed during this increment before the passing runs: the first e2e assertion for the overdue filter omitted items that were not yet completed at that point (test fix), and the worker's `as_of` carried nanoseconds in the snapshot while PostgreSQL `timestamptz` stores microseconds, so the stored snapshot and a fresh read formatted differently; the worker now truncates `now` to microseconds before computing, storing, and formatting. Outbound delivery of owner summaries (WhatsApp/email/export), post-pilot Baserow migration, and multi-instance coordination remain **not built** and **To verify**. The n8n polling workflow and the WhatsApp provider path remain **not built** and **To verify**; ODK submission ingestion was added in the next addendum.

### ODK submission ingestion addendum (2026-12-30)

An eleventh local increment added the dedicated ODK submission ingestion endpoint (B5) for n8n-forwarded breakdown references. No migration, table, or environment setting changed. It was rebuilt and verified locally on 2026-12-30 against the existing synthetic-data stack:

| Check | Command (repository root unless noted) | Result |
| --- | --- | --- |
| Rust workspace tests | From `engine` with `cargo` and MSYS2 UCRT64 `g++` on `PATH`: `cargo test --workspace` | PASS — `34 passed; 0 failed` (`core` 26 = 7 digest + 7 event-time + 6 transitions + 6 wire; `engine-ffi` 7; `infra` projection sanitization 1) |
| Compose stack rebuild | `docker compose up -d --build --wait`; `docker compose ps` | All 4 services healthy (`api`, `postgres`, `redis`, `mongo`); loopback ports only; stack left running healthy |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `4063 checks passed`, sections 1–22 |
| Backup/restore drill | `python tools/backup_drill.py` | PASS — 34 checks; dump restored into disposable scratch PostgreSQL; 20 tables, 48 indexes, 2 triggers, 50 CHECK constraints verified; scratch container removed |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 232 local links checked in 13 Markdown files (includes the local-only SUUSERREADME); env hygiene; 78 text files scanned |

Addendum coverage: `POST /v1/tenants/{tenant_id}/factories/{factory_id}/ingest/odk/submissions` accepts only a strict minimal body (`submission_id`, `form_version`, `asset_id`, `occurred_at`, optional `actor_id`/`actor_role`) and uses `deny_unknown_fields` so raw-evidence fields (photo references, base64 photo, answers, device metadata) are rejected with `400 invalid_request`; `submission_id` is bounded to 1–196 characters of `[A-Za-z0-9._:-]` so the derived event ID `odk:{submission_id}` fits the 200-character event-ID limit, and `form_version` is trimmed 1–200 characters without control characters. It resolves auth and role exactly like `POST .../tickets` (token-derived actor, membership role `operator_reporter`, optional `actor_id` assertion and held `actor_role`, multi-role actors must select a role, unknown factory `404` before role checks, non-members `403`, non-operator roles `403 role_not_allowed`). A new submission returns `201` with the standard applied ticket body and stores `source_submission_id`/`source_form_version` in the ledger and projection outbox payload; an identical redelivery returns `200` with `Idempotent-Replay: true` and no duplicate ticket; differing payloads on the same derived event ID return `409 event_id_conflict`; source-submission uniqueness is shared with the generic ticket endpoint in both directions (`409 source_submission_conflict`); assets from another factory return `404`; and the same submission ID used in another factory conflicts on the global derived event ID. The n8n side is documented as resolving the scanned QR through the directory API before calling the endpoint; ODK Central integration, the ODK form itself, and the n8n forwarding workflow remain **not built** and **To verify**. Two test-only issues were fixed during this increment (the projection-outbox source-reference assertions needed to read the `jsonb` payload columns, with explicit parentheses around the JSON text extraction); the API code passed as written. The n8n polling workflow, the WhatsApp provider path, and outbound owner-summary delivery remain **not built** and **To verify**. (superseded for the form artifacts, forwarding workflow, and local Central exercise by the 2026-12-31 addenda below; deployed ODK Central integration remains **To verify**).

### ODK form artifacts and n8n forwarding addendum (2026-12-31)

A documentation-and-integration-assets increment added the ODK breakdown/correction form design, build tooling, generated form artifacts and synthetic media, and the ODK→engine n8n forwarding workflow export. No engine source, migration, Compose service, or environment setting changed. Verified locally on 2026-12-31 on synthetic data only:

| Check | Command / setup | Result |
| --- | --- | --- |
| ODK form build and validation | `python tools/build_odk_forms.py --validate --force` (Python 3.14.6 venv, openpyxl 3.1.5, pyxform 5.0.0, Java 25.0.1, bundled ODK Validate jar) | Exit `0`; 3 synthetic media CSVs, 2 XLSX, 2 XForm XML written under `integrations/odk/`; pyxform reported no warnings; direct ODK Validate exited `0` with `>> Xform parsing completed!` / `>> Xform is valid!` for both forms; repeat builds byte-identical |
| n8n forwarding workflow (local) | `n8nio/n8n:3.7.7` Docker image; local mock ODK Central OData endpoint (Basic auth, 2 pages, 3 synthetic rows); live local engine stack (`host.docker.internal:8080`); synthetic tenant/factory/asset + `operator_reporter` actor; workflow imported with `import:workflow`, test credentials imported privately | Two OData requests (initial + `$skiptoken=1`); 3 submissions → 3 QR lookups → 3 ingest calls → 3 tickets in `New` with `event_id = odk:{submission_id}`; replay returned `replayed: true` with the same ticket ids; a new 4th submission created one new ticket; an empty page window ended successfully with no downstream calls; an unknown QR failed the execution at the lookup (`404 not_found`) without creating a ticket; the unedited placeholder config failed fast at **Build Window** |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 290 local links checked in 16 Markdown files; env hygiene; 88 text files scanned |
| Diff check | `git diff --check` | Exit `0`, no whitespace errors |

Addendum coverage: the forms are built by `tools/build_odk_forms.py` from validated XLSForm definitions and documented in `docs/odk-form-design.md` and `integrations/odk/README.md`; the forwarding workflow and its local test record, failure triage, and To-verify register are in `integrations/n8n/README.md`. Because the CLI `n8n execute` command requires an Execute Workflow Trigger, the local test used a copy with the Schedule Trigger swapped for an Execute Workflow Trigger; the committed workflow keeps the Schedule Trigger. Not done and **To verify**: no ODK Central instance was available in this increment, so the forms were not uploaded/published there and no Central API call was executed against a live server (superseded for local self-hosted Central upload/publish and forwarding by the live local Central addendum below, and for reporter identity mapping by the lifecycle-action/reporter-attribution addendum below; deployed Central, ODK Collect device testing, deployed n8n, retry path, correction ingestion, and dead-letter/quarantine handling remain unverified). Engine tests (`cargo test --workspace`, `python engine/tests/e2e.py`) were not rerun in this increment because no engine code changed; the local engine stack stayed healthy throughout.

### ODK live local Central and n8n forwarding addendum (2026-12-31)

A local deployment-and-test increment exercised the forms and forwarding workflow against a **local self-hosted ODK Central instance** plus n8n 3.7.7 and the live local engine stack on synthetic data. No engine source, migration, Compose service, or environment setting changed; test credentials, generated workflow/credential copies, and helper scripts stayed outside the repository.

- Environment: ODK Central Docker Compose stack built from `getodk/central` master commit `86631e1` (server submodule `e8e79703763fb06713b939f74fe010f51b39255f`), self-signed TLS on local-only ports 18080/18443, synthetic project `1`; `n8nio/n8n:3.7.7` Docker image; live local engine stack at `http://host.docker.internal:8080`; synthetic tenant/factory/asset and `operator_reporter` actor.
- Central setup: admin web user created via the Central CLI; dedicated web user created via API and granted the built-in project `viewer` role; both forms uploaded as drafts, three synthetic CSV media attachments uploaded to each draft, drafts published, published attachments confirmed (`exists: true`); synthetic breakdown submission with photo and synthetic correction submission accepted.
- Workflow: private copy generated from `integrations/n8n/factoryboy-odk-forwarding.json` with live URLs/IDs, `allowUnauthorizedCerts: true` for the local self-signed certificate only, and the test-only Execute Workflow Trigger swap; imported with `n8n import:workflow`; credentials imported with `n8n import:credentials` after initializing the data directory's encryption key; executed with `n8n execute`.

| Check | Setup | Result |
| --- | --- | --- |
| Form upload, media, publish | Central API on local self-hosted instance | Both forms published with `assets.csv`, `reporters.csv`, `categories.csv`; published attachments reported `exists: true`. PASS |
| Breakdown submission and OData row | Synthetic breakdown XML + photo attachment; viewer Basic-auth OData read | Accepted; OData row had `__id = uuid:{instanceID}`, `__system.formVersion = 2026123101`, top-level `asset_code`/`occurred_at` (`2026-12-31T04:00:36Z`), nested `asset_group`, `__system.submissionDate`, `attachmentsPresent: 1`. PASS |
| OData `Accept` header | n8n fetch to Central | Default multi-type `Accept` returned `406` (`406.1`, allowed `application/json,json`); adding `Accept: application/json` to the HTTP nodes fixed it. PASS after fix |
| First forwarding run | n8n 3.7.7 `execute` against local Central + live engine | 1 submission → QR lookup → ingest `applied`, `replayed: false`; ticket `4e9a6c32-7755-4ce6-a608-e89302aeede8` in `New`; timeline event `ticket.created` with `event_id = odk:uuid:e344fd5c-64c6-4ea0-bbd3-dc887bd04e81`, `source_form_version = 2026123101`. PASS |
| Replay run | Same window executed again | `replayed: true`, `outcome: applied`, same ticket id; ticket count unchanged (no duplicate). PASS |
| Correction form separation | Synthetic correction submission on `factoryboy_breakdown_correction`; viewer OData reads on both forms; forwarding rerun | Correction accepted; breakdown OData returned only the breakdown row; correction OData returned only the correction row; forwarding processed only the breakdown row (replay). PASS |
| Pagination live | `@odata.nextLink`/`$skiptoken` with >1 row | Not exercised live (single-row result); covered only by the mock Central test. **To verify** on the deployed version |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 294 local links checked in 16 Markdown files; env hygiene; 88 text files scanned |
| Diff check | `git diff --check` | Exit `0`, no whitespace errors |

Addendum coverage: local self-hosted Central upload/publish/media, Basic-auth web-user OData read with the built-in `viewer` role, OData row shape/UTC `occurred_at`/single-row `$filter`, the `Accept: application/json` requirement, correction-form separation, and one end-to-end forwarding run plus idempotent replay were verified locally. Not done and **To verify**: deployed/production ODK Central version, live OData pagination (`@odata.nextLink`/`$skiptoken`) and `$orderby`, ODK Collect device/offline behaviour, real per-factory media, deployed n8n import/activation/schedule/retry/failure notifications, correction ingestion/linking, and dead-letter/quarantine/alerting; reporter identity mapping (added after this addendum) is covered in the lifecycle-action/reporter-attribution addendum below. Engine tests (`cargo test --workspace`, `python engine/tests/e2e.py`) were not rerun because no engine code changed; the local engine stack stayed healthy.

### Lifecycle action page, production-mode gating, and reporter attribution addendum (2026-12-31)

A pilot-hardening increment (Workstream B; [ADR 0005](docs/decisions/0005-lifecycle-action-and-reporter-attribution.md), **Proposed**) added `FB_ENV` production-mode gating with fail-closed bootstrap, the `factoryboy-api create-admin` first-admin CLI, `GET /action` + `GET /v1/me` for pilot lifecycle actions, and ODK reporter attribution via an admin-managed ingest-service flag and optional `reporter` ingest field, plus the n8n workflow `reporter` mapping. No existing role/transition rules or vendor syntax changed; test credentials and helper scripts stayed outside the repository. Verified locally on 2026-12-31 on synthetic data only:

| Check | Command / setup | Result |
| --- | --- | --- |
| Rust workspace tests | `cargo test --workspace` (from `engine/`, Rust 1.101.0, g++ 16.2.0) | PASS — 44 passed, 0 failed (`api` 10 config/deployment-mode tests, `core` 26, `engine-ffi` 7, `infra` 1) |
| Compose rebuild | `docker compose up -d --build --wait` | PASS — 4 services healthy; migration `202612310001_ingest_service.sql` applied (`ingest_service_actors`) |
| End-to-end tests | `python engine/tests/e2e.py` (stack up) | PASS — `4304 checks passed`, sections 1–24 (previous 4063 + section 23 and 24 additions) |
| Production-mode gating | e2e section 23: `docker compose run --rm --no-deps -e FB_ENV=production -e FB_BOOTSTRAP_TOKEN=<synthetic> api`; second production API container on `127.0.0.1:8081` with `FB_BOOTSTRAP_TOKEN=` | First exits non-zero naming `FB_BOOTSTRAP_TOKEN`; second is healthy, `POST /v1/auth/bootstrap` → `403 bootstrap_disabled`, bogus bearer `GET /v1/tenants` → `401`; container removed |
| First-admin CLI | e2e section 23: `docker compose run --rm --no-deps api create-admin <actor_id>` (development and production-with-empty-bootstrap); invalid actor id | Exit 0 with one-time `{"actor":...,"token":...}`; token works with `GET /v1/me` as `is_admin: true`; invalid actor id exits non-zero |
| Action page + `GET /v1/me` | e2e section 23: unauthenticated `GET /action`; `/v1/me` no-auth/non-admin/admin; page-contract flow with `web:{uuid}` event IDs | `/action` → `200 text/html` with CSP/no-store headers and no external URLs; `/v1/me` → `401` without token, own memberships only; operator/supervisor/owner flow via transition API (`New → Acknowledged → Resolved → Verified`, reopen to cycle 2); wrong role `403`; stale state `409 stale_ticket_state`; ledger actor checked via psql |
| Reporter attribution | e2e section 24: admin-managed `POST/DELETE /v1/actors/{actor_id}/ingest-service`; ingest with `reporter` = actor A/B, absent, unknown, non-operator, self; non-service actor | Reporter A attributed in `event_ledger` (`actor_id`, `operator_reporter`) and replayed idempotently; same submission with reporter B → `409 event_id_conflict`; unknown/non-operator reporter → `400 invalid_request` with no ticket; non-service actor asserting another reporter → `403`; after DELETE the same assertion → `403`; admin flag endpoints enforce `403`/`404` |
| n8n reporter mapping (local) | Private copy of `integrations/n8n/factoryboy-odk-forwarding.json` with mock Central and live local engine (n8n 3.7.7; synthetic tenant/factory/asset; reporter actor `rep-a671c618`, ingest-service actor `n8n-ingest-a671c618`) | Run 1: success, `replayed: false`, `event_id = odk:uuid:b4-a671c618-1`; psql ledger `actor_id = rep-a671c618`, role `operator_reporter`. Run 2: `replayed: true`, same ticket. Run 3 (unknown reporter row): n8n execution failed with engine `400 invalid_request`, no ticket created |
| Formatting | `rustfmt --check --edition 2021 engine/crates/api/src/{main,config,dto,http}.rs` and `rustfmt --check --edition 2021 engine/crates/infra/src/auth_store.rs` | Exit `0` for the changed Rust files (the pre-existing workspace is not fully rustfmt-clean; formatting-only churn in unrelated files was reverted) |
| Repository check | `python tools/check_repo.py` | PASS — 15/15 required files; 320 local links checked in 17 Markdown files; env hygiene; 91 text files scanned |
| Diff check | `git diff --check` | Exit `0`, no whitespace errors |

Addendum coverage: production-mode fail-closed bootstrap and `create-admin` CLI, `/v1/me` and `/action` page HTTP contract with security headers, lifecycle role/stale-state enforcement from page-shaped requests, ingest-service flag management and reporter-attributed ingestion (engine and local n8n forwarding), and the n8n `reporter` mapping were **Verified locally** on synthetic data. Not done and **To verify**: browser/mobile UAT on the action page, TLS termination at a reverse proxy and secret-manager storage on the target deployment, production identity/SSO/MFA, deployed ODK Central/n8n versions and live reporter values, Baserow operational UI/projections, WhatsApp/owner-summary outbound delivery, and correction ingestion. The e2e harness now caches Compose container IDs for `psql`/`mongosh` calls (same commands via `docker exec`; faster, avoiding the time-sensitive section 17 window).

## Safety, privacy, and scope limits

- This is a local prototype on synthetic data. It has **local prototype bearer-token auth only, no production authentication or identity provider**; do not expose it publicly or load real customer data.
- The [Local verification record](#local-verification-record-2026-12-29) is prototype evidence only, not a pilot or independent validation.
- Never commit secrets, credentials, customer names, phone numbers, production exports, or filled onboarding checklists. Keep local configuration outside the repository.
- Raw evidence stays in ODK Central (later); PostgreSQL stores source references only. MongoDB stores only derived timeline fields — no raw photos, free-text evidence, phone numbers, or secrets.
- AI triage is default-off and deferred for the pilot; any future AI output may only advise and never change ticket state automatically.
- **No silent scope expansion:** sensors/PLCs, ERP, inventory, CCTV, predictive maintenance, AI autopilot, inbound WhatsApp actions, custom reports, and per-client hardware/servers are out of scope unless the docs are explicitly updated and decided.
- Legal/DPDP review, India-region hosting, retention schedule, DPAs, and vendor pricing remain **To verify** before any real customer data or payment. The docs are not legal advice.
- Existing vendor/licence/pricing statements are prior research (2026-12-29; source to record), not Verified claims.

## Documentation map

- [docs/README.md](docs/README.md) — full documentation index.
- [docs/mvp-scope.md](docs/mvp-scope.md) — pilot scope, workflow, roles, evidence, PM, metrics, acceptance scenarios.
- [docs/architecture.md](docs/architecture.md) — system architecture, ownership, event contract, security, deployment, verification register (T1–T22).
- [docs/odk-form-design.md](docs/odk-form-design.md) — ODK breakdown and linked correction form design, media contracts, ingestion boundary, UAT matrix, To-verify register.
- [integrations/n8n/README.md](integrations/n8n/README.md) — n8n ODK→engine forwarding workflow, configuration, local test record, failure triage.
- [docs/pilot-offer.md](docs/pilot-offer.md) — commercial hypothesis and 14-day plan.
- [docs/runbook.md](docs/runbook.md) — draft operating procedures.
- [docs/decisions/0001-stack.md](docs/decisions/0001-stack.md) — proposed pilot stack.
- [docs/decisions/0002-engine-service.md](docs/decisions/0002-engine-service.md) — proposed engine service and ownership (local slice implementation status noted).
- [docs/decisions/0003-pilot-decisions.md](docs/decisions/0003-pilot-decisions.md) — accepted pilot decisions: claim-endpoint dispatch, engine-owned notification/escalation config, engine-internal escalation scheduler, hardened bearer-token pilot auth.
- [docs/decisions/0004-pm-register-and-owner-summary.md](docs/decisions/0004-pm-register-and-owner-summary.md) — pilot build decisions: engine-owned PM register and owner-summary cadence/delivery snapshots for the pilot; outbound delivery To verify.
- [docs/decisions/0005-lifecycle-action-and-reporter-attribution.md](docs/decisions/0005-lifecycle-action-and-reporter-attribution.md) — proposed pilot lifecycle action page (`GET /action`, `GET /v1/me`), ODK reporter attribution via an ingest-service actor flag, and production-mode gating; implemented and verified locally, owner acceptance pending.
- [tools/README.md](tools/README.md) — repository checker details.

## Documentation conventions

- Use **relative Markdown links** that resolve; link to definitions instead of duplicating them.
- Label the knowledge type: **Verified** (requires an as-of date and a recorded source/run), **Verified locally** (local prototype run recorded in this README's [Local verification record](#local-verification-record-2026-12-29), not pilot/independent validation), **Prior research (source to record)**, **To verify**, **Proposed**, **Draft**, or **Hypothesis**. Proposed behaviour is not a claim that it exists or passed.
- Use INR (₹), ISO dates, and the canonical terms in the glossary below. Ticket statuses, events, and roles must match [docs/mvp-scope.md](docs/mvp-scope.md).
- Keep India-first, Asia-ready configuration boundaries (timezone, language, shifts/business hours, categories, criticality, SLA/escalation, notifications, currency) intact: changes later should be configuration, not code forks or per-client servers.

## Glossary

| Term | Meaning |
| --- | --- |
| **Tenant / factory** | A paying or pilot customer organization and one plant/site. Isolation is required between tenants and between factories of one tenant. |
| **Actor** | An authenticated principal (named account or service identity) recorded as `actor_id` on events. In the local prototype slice, actors authenticate with opaque bearer tokens and hold per-factory role memberships; platform admins may flag an actor as an ingest service so ODK-forwarded tickets are attributed to the reporter actor ([ADR 0005](docs/decisions/0005-lifecycle-action-and-reporter-attribution.md)); production identity is not implemented. |
| **Factory membership** | A workflow role (`operator_reporter`, `supervisor_technician`, or `owner_manager`) held by an actor in one tenant/factory scope. Required for lifecycle actions and scoped reads in the local prototype; platform admins bypass factory membership for admin operations and reads. |
| **Bearer token (prototype)** | Local opaque credential (`fb_` + 64 hex characters) issued once by the local actor/bootstrap API; only its SHA-256 hash is stored. Not a production authentication mechanism. |
| **Asset** | A machine, line, or maintainable item in a factory's critical asset list; mapped one-to-one with a reusable-never QR label. |
| **Ticket** | The durable record of one reported breakdown problem for an asset; it can contain multiple work cycles. |
| **Cycle** | One attempt to acknowledge and resolve a ticket, numbered from 1. Every cycle must be acknowledged before it can be resolved. |
| **Verified** | The normal successful end state of a cycle, reached from `Resolved` by an authorized verification action; also used as a documentation evidence label with an as-of date. |
| **Closed** | Reporting-only label for a ticket whose current cycle is `Verified` with no open cycle. It is **not** a status. |
| **Reopened** | Ticket status that starts a new work cycle after Still Down, failed verification, or recurrence; requires fresh acknowledgement. |
| **Event** | An immutable, uniquely identified (`event_id`) fact about a ticket or notification, used for idempotent processing and audit. |
| **Event ledger** | The append-only PostgreSQL `event_ledger` of processed event IDs, payload digests, outcomes, and recorded results written by the Rust API; the deduplication authority. |
| **Idempotent replay** | Resubmitting the same `event_id` with the same payload digest returns the recorded outcome without mutation (`replayed: true` and `Idempotent-Replay: true` in the local API). Same `event_id` with a different payload is `event_id_conflict` (409) with no mutation. |
| **Projection outbox** | PostgreSQL rows written in the same transaction as applied ticket changes, consumed by the worker to idempotently upsert MongoDB `ticket_events`. Not the notification outbox. |
| **Outbox** | Durable queue of pending notifications with delivery state, written transactionally by the engine in the same PostgreSQL transaction as the ticket change or escalation firing (implemented locally with per-recipient rows, a dispatch claim/outcome lease interface, and the escalation scheduler); the n8n/WhatsApp dispatch execution is not built. |
| **PM** | Preventive maintenance: the pilot’s asset list plus a checklist/register of due, overdue, and completed items, without an automatic recurrence engine. |
| **Vertical slice** | Narrow local end-to-end implementation of the engine (tenant/factory/asset/ticket creation, transitions, ledger, timeline projection) on synthetic data; implemented and locally verified, not pilot-ready. |
| **MRR** | Monthly recurring revenue from signed, paid monthly subscriptions. Free pilots, LOIs, setup fees, and pipeline are excluded. |
