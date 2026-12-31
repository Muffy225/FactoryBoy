# FactoryBoy

FactoryBoy is a **Factory Maintenance Registry** for industrial maintenance teams. It covers offline QR-based breakdown capture, a deterministic ticket/cycle workflow, one escalation rule, a basic preventive-maintenance (PM) register, and short owner reporting. Optional local AI triage is deferred and off by default. FactoryBoy is unrelated to the Python `factory_boy` library.

This repository contains the architecture and design documentation plus a **local synthetic-data engine prototype**. Pilot integrations and production deployment are not complete or validated. See [Work progress](#work-progress).

## Contents

- [Architecture overview](#architecture-overview)
- [Ticket workflow and roles](#ticket-workflow-and-roles)
- [Data ownership](#data-ownership)
- [Implemented versions](#implemented-versions)
- [Work progress](#work-progress)
- [Repository layout](#repository-layout)
- [Documentation](#documentation)
- [Local verification record (2026-12-29)](#local-verification-record-2026-12-29)
- [Documentation conventions](#documentation-conventions)
- [Glossary](#glossary)

## Architecture overview

The design adds a Rust/C++ engine service alongside ODK Central (raw evidence), Baserow (operational UI and non-engine configuration), n8n (stateless orchestration), and WhatsApp Cloud API (outbound notifications). Ownership rules are in [ADR 0002](docs/decisions/0002-engine-service.md) and [docs/architecture.md](docs/architecture.md).

```text
Factory users (operator/reporter, supervisor/technician, owner/manager)
   |  offline QR scan, breakdown photo/form
   v
ODK Collect ---> ODK Central (raw evidence, linked corrections)
                       |
                       | submission references
                       v
                    n8n (stateless orchestration; no durable business state)
                       |  forwarding + dispatcher workflows built locally
                       v
      Rust API + C++ transition engine  <----> WhatsApp Cloud API (outbound)
      (sole writer of engine-managed state)
         |
         +--> PostgreSQL: canonical tenants/factories/assets/QR,
         |                tickets/cycles/history, event_ledger,
         |                outbox state, pilot PM/owner-summary records
         +--> Redis: ephemeral rate-limit counters + event-result cache (fail-open)
         +--> MongoDB: rebuildable ticket_events timeline projection
         |
         +--> Baserow: operational UI + non-engine config/registers
                       (pilot deviations: notification/escalation config in ADR 0003,
                       PM register and owner-summary schedule in ADR 0004)
```

- **PostgreSQL** is the single authority for engine-managed state and the append-only event ledger.
- **C++** owns only the deterministic transition matrix and cycle arithmetic behind a versioned C ABI.
- **Redis** is bounded and ephemeral: rate limits and an event-result cache only; no locks; failure never changes canonical state.
- **MongoDB** is a rebuildable read model for the ticket timeline, fed asynchronously from PostgreSQL's projection outbox. It is never consulted for transitions, authorization, or idempotency.
- **Baserow** remains operational UI and owner of non-engine registers/config; direct edits to engine-managed status/cycle fields are disabled before read-only projections are enabled.
- **n8n** remains stateless orchestration; retries are safe because every lifecycle action carries a unique durable `event_id`.
- **ODK Central** owns raw evidence; PostgreSQL stores only source references (`source_submission_id`, `source_form_version`), never raw photos or free-text evidence.
- **No dual writers:** never run Baserow and the engine as competing ticket authorities.

Locally implemented: the Rust API + C++ engine, PostgreSQL, Redis, MongoDB, the engine-served minimal `/action` lifecycle page ([ADR 0005](docs/decisions/0005-lifecycle-action-and-reporter-attribution.md), Proposed), the ODK form artifacts, the ODK-to-engine n8n forwarding workflow, and the n8n notification dispatcher workflow (tested against a local WhatsApp Cloud API stub; not called against the real provider). Not deployed or connected as production services: ODK Central, n8n, Baserow, WhatsApp. Real WhatsApp provider delivery, outbound owner-summary delivery, and deployed/live integrations remain partial or proposed.

## Ticket workflow and roles

Canonical workflow from [docs/mvp-scope.md](docs/mvp-scope.md); the C++ engine enforces this exact matrix:

| Action / event | From -> To | Allowed role(s) | Cycle effect |
| --- | --- | --- | --- |
| Create (`ticket.created`) | (none) -> `New` | `operator_reporter` | Starts cycle 1 |
| Acknowledge (`ticket.acknowledged`) | `New` or `Reopened` -> `Acknowledged` | `supervisor_technician` | Unchanged; fresh acknowledgement required on a reopened cycle |
| Resolve (`ticket.resolved`) | `Acknowledged` -> `Resolved` | `supervisor_technician` | Unchanged |
| Verify (`ticket.verified`) | `Resolved` -> `Verified` | `operator_reporter` or `owner_manager` | Unchanged; normal successful end state of a cycle |
| Still Down (`ticket.still_down`) | `Resolved` -> `Reopened` | `operator_reporter` | New cycle (`cycle_no` + 1), reason `still_down` |
| Reopen (`ticket.reopened`) | `Resolved` -> `Reopened` | `owner_manager` | New cycle (+1), reason `failed_verification` |
| Reopen (`ticket.reopened`) | `Verified` -> `Reopened` | `owner_manager` | New cycle (+1), reason `recurrence`; prior cycle keeps `verified_at` |

Rules that always hold:

- `cycle_no` starts at 1 and increments by exactly 1 only on entry to `Reopened`.
- **`Closed` is a reporting label, never a status.** A verified ticket with no open cycle may be reported as Closed. `Verified` is the normal successful end state.
- Every lifecycle action carries a globally unique `event_id`. Replaying the same `event_id` with the same payload returns the recorded outcome without mutation. Reusing the same `event_id` with a different payload is a conflict with no mutation.
- Expected `status` and `cycle_no` are checked on each transition; stale expectations are rejected.
- An ODK `instanceID` may seed a creation event ID only; every later action needs a new `event_id`.

Roles are **proposed** and unverified. The local prototype provides bearer-token authentication with per-factory role memberships (T3 local subset): the actor identity comes from the token, and an optional `actor_role` body field selects among memberships the actor holds in that factory. It is **not production authentication**; there is no identity provider, session, MFA, or production role mapping, and prototype role checks are not a production security boundary. Production-mode bootstrap gating and the first-admin CLI are implemented locally; TLS and production identity remain **To verify**.

## Data ownership

| Store | Role | Authoritative? |
| --- | --- | --- |
| **PostgreSQL** | Tenants, factories, assets/QR mapping, tickets, cycles/history, append-only `event_ledger` (PK `event_id`), projection outbox, notification outbox/configuration, escalation firings, pilot PM register and owner-summary schedule/deliveries | **Yes - sole system of record for engine-managed state** |
| **Redis** | Rate-limit counters and short-lived event-result cache; no locks; fail-open | No - loss only resets limits/cache |
| **MongoDB** | `ticket_events` timeline projection fed from the PostgreSQL outbox; idempotent upsert by `event_id`; no raw evidence | No - derived and rebuildable |
| **ODK Central** (proposed) | Raw submissions, photos, form versions, linked corrections | Yes for raw evidence only |
| **Baserow** (proposed) | Operational UI; report definitions and other non-engine config; read-only projections later. Pilot deviations: recipients/escalation settings/business hours/holidays ([ADR 0003](docs/decisions/0003-pilot-decisions.md)) and PM register plus owner-summary schedule/deliveries ([ADR 0004](docs/decisions/0004-pm-register-and-owner-summary.md)) are engine-owned in PostgreSQL | Yes for non-engine config only |
| **n8n** (proposed) | Stateless workflow orchestration; calls the Rust API | No durable business state |

## Implemented versions

| Component | Implemented version / artifact | Local status |
| --- | --- | --- |
| C++ transition engine | C ABI v1 (`engine/native/engine`) | Implemented and tested locally; 10,012 native checks pass |
| Rust workspace | Crates `core`, `engine-ffi`, `infra`, `api`; Rust 1.101.0 toolchain verified | Implemented locally; 44 workspace tests pass |
| HTTP API | Axum 0.8.9 service; SQLx 0.9.1, Redis 1.8.6, MongoDB 3.11.0 clients | Implemented locally; e2e sections 1-24 pass |
| PostgreSQL schema | 9 migrations, `202612290001_init` through `202612310001_ingest_service` | Implemented locally |
| Local stack | `postgres:17-alpine`, `redis:7-alpine`, `mongo:8.0`; API built with `rust:1.101.0-bookworm` / `debian:bookworm-slim` | 4 Compose services healthy locally |
| ODK forms | `factoryboy_breakdown` and `factoryboy_breakdown_correction`, version `2026123101`; XLSForms, generated XForms, synthetic media | Built and validated offline (pyxform 5.0.0, ODK Validate); exercised on a local self-hosted ODK Central instance |
| ODK ingestion endpoint | `POST /v1/tenants/{tenant_id}/factories/{factory_id}/ingest/odk/submissions` with optional `reporter` attribution | Implemented locally; e2e sections 22 and 24 pass |
| n8n forwarding workflow | `integrations/n8n/factoryboy-odk-forwarding.json`, tested with n8n 3.7.7 | Built and tested locally; not deployed |
| Notification dispatcher workflow | `integrations/n8n/factoryboy-notification-dispatcher.json`, tested with n8n 3.7.7 and a local WhatsApp Cloud API stub | Built and tested locally (`tools/n8n_dispatch_drill.py`, 40 checks); real WhatsApp provider not called; not deployed |
| Lifecycle action page | `GET /action` and `GET /v1/me` ([ADR 0005](docs/decisions/0005-lifecycle-action-and-reporter-attribution.md), Proposed) | Implemented locally; HTTP contract tested, browser/device UAT To verify |

## Work progress

| Subsystem | Status | Remaining work size | Summary |
| --- | --- | --- | --- |
| Engine core: C++ transition engine, Rust domain/FFI, API, PostgreSQL ledger/persistence, Redis, MongoDB timeline | **Completed** (local synthetic prototype) | None | Exhaustive transition matrix, event-time and digest rules, idempotent ledger, timeline projection, 44 Rust tests, 4,304 e2e checks |
| Ticketing, directory/QR reads, PM register, owner-summary metrics/snapshots, ODK ingestion, prototype auth subset, `/action` page | **Completed** (local synthetic prototype) | None for local scope | All covered by e2e sections 13-24 and documented in [docs/architecture.md](docs/architecture.md) |
| Prototype auth and pilot hardening | **Partial** | Small-Medium (deployment) | Bearer tokens, memberships, rotation/revocation, `/v1/me`, production-mode bootstrap gating, first-admin CLI, ingest-service flag done locally; production identity/SSO/MFA and TLS **To verify** |
| Notification subsystem | **Partial** | Medium | Engine outbox, recipient/escalation configuration, claim/outcome lease interface, escalation scheduler, and n8n notification dispatcher workflow (local WhatsApp Cloud API stub) done locally; real WhatsApp Cloud API provider/template/opt-in delivery and deployed activation **To verify** |
| ODK framework | **Partial** | Small-Medium | Form design, XLSForms/XForms, synthetic media, offline validation, local Central upload/publish/submission exercise, forwarding workflow done; ODK Collect device UAT, deployed Central, correction ingestion **To verify** |
| n8n framework | **Partial** | Medium | ODK-to-engine forwarding workflow and notification dispatcher workflow built and locally tested (including `tools/n8n_dispatch_drill.py`); real WhatsApp provider delivery and outbound owner-summary delivery not built |
| Lifecycle action UI | **Partial** | Small-Medium | Minimal `/action` page and contract tests done; browser/device UAT, deployed TLS, and Baserow UI pending |
| Baserow operational UI/config/projections | **Pending** (local API probe only) | Large | Baserow 3.0.3 API probed locally 2026-12-31 ([integrations/baserow/README.md](integrations/baserow/README.md)); schema/config, views, projection sync, and direct-edit freeze not built; engine-owned pilot configuration is the interim path (ADRs 0003/0004) |
| Production deployment, secrets, backup/restore | **Partial** | Medium | Local Compose stack and local backup/restore drill exist; target deployment, TLS, secret manager, encryption/schedule **To verify** |
| AI triage | **Pending** (deferred, default off) | Large | Not part of the pilot build; any future output may only advise |

## Repository layout

| Path | Purpose |
| --- | --- |
| `engine/` | Rust API/domain/infra crates, C++ transition module, migrations, Dockerfile, and end-to-end suite |
| `integrations/odk/` | ODK XLSForms, generated XForms, synthetic media, and usage notes |
| `integrations/n8n/` | n8n workflow exports and README |
| `integrations/baserow/` | Baserow API probe notes, proposed schema/projection plan, and To-verify register |
| `docs/` | Architecture, pilot scope, ADRs, ODK form design, runbook, and documentation index |
| `tools/` | Repository checker, local backup/restore drill, ODK form builder, and local n8n dispatcher drill |
| `templates/` | Blank pilot onboarding template |
| `compose.yaml` | Local synthetic-data stack (API, PostgreSQL, Redis, MongoDB) |
| `.env.example` | Placeholder-only deployment input register |

## Documentation

- [docs/README.md](docs/README.md) - documentation index.
- [docs/architecture.md](docs/architecture.md) - system architecture, ownership, engine slice contract, security, deployment, verification register (T1-T23).
- [docs/mvp-scope.md](docs/mvp-scope.md) - pilot scope, workflow, roles, evidence, PM register, metrics, acceptance scenarios.
- [docs/odk-form-design.md](docs/odk-form-design.md) - ODK breakdown and linked correction form design, media contracts, ingestion boundary, UAT matrix, To-verify register.
- [integrations/odk/README.md](integrations/odk/README.md) - form artifacts, build/validation, and local Central test notes.
- [integrations/n8n/README.md](integrations/n8n/README.md) - n8n forwarding and notification dispatcher workflows, configuration, credentials, local test records, failure triage.
- [integrations/baserow/README.md](integrations/baserow/README.md) - Baserow local API probe, proposed schema/projections, To-verify register.
- [docs/runbook.md](docs/runbook.md) - draft operating procedures.
- [docs/decisions/0001-stack.md](docs/decisions/0001-stack.md) - proposed stack (partially superseded by ADR 0002).
- [docs/decisions/0002-engine-service.md](docs/decisions/0002-engine-service.md) - proposed Rust API + C++ engine and ownership rules.
- [docs/decisions/0003-pilot-decisions.md](docs/decisions/0003-pilot-decisions.md) - pilot decisions: claim-endpoint dispatch, engine-owned notification/escalation config, engine-internal escalation scheduler, hardened bearer-token pilot auth.
- [docs/decisions/0004-pm-register-and-owner-summary.md](docs/decisions/0004-pm-register-and-owner-summary.md) - pilot build decisions: engine-owned PM register and owner-summary cadence/delivery snapshots; outbound delivery To verify.
- [docs/decisions/0005-lifecycle-action-and-reporter-attribution.md](docs/decisions/0005-lifecycle-action-and-reporter-attribution.md) - proposed lifecycle action page, ODK reporter attribution, and production-mode gating.
- [templates/pilot-onboarding.md](templates/pilot-onboarding.md) - blank per-pilot onboarding checklist.
- [tools/README.md](tools/README.md) - repository checker and tool notes.

## Local verification record (2026-12-29)

**Local synthetic-data prototype verification only**; this is not pilot validation, independent validation, or a production security assessment. It is referenced by the verification register in [docs/architecture.md](docs/architecture.md#integration-verification-register) as `Verified locally`.

| Check | Last recorded local result |
| --- | --- |
| C++ transition engine tests | PASS - 10,012 checks, 0 failures (2026-12-29) |
| Rust workspace tests | PASS - 44 passed, 0 failed (2026-12-31) |
| Local Compose stack | 4 services healthy: `api`, `postgres`, `redis`, `mongo` (2026-12-31) |
| End-to-end suite (`engine/tests/e2e.py`) | PASS - 4,304 checks across sections 1-24 (2026-12-31) |
| Repository check (`tools/check_repo.py`) | PASS (2026-12-31) |
| Backup/restore drill (`tools/backup_drill.py`) | PASS - 34 checks over 20 tables (2026-12-30) |
| ODK form build and validation | pyxform 5.0.0 no warnings; ODK Validate valid for both forms (2026-12-31) |
| Local self-hosted ODK Central exercise | Forms uploaded/published with media; synthetic breakdown + correction submissions; OData and forwarding/replay verified (2026-12-31) |
| n8n ODK forwarding workflow | Mock Central + live engine; local Central + n8n 3.7.7 + live engine; reporter attribution mapping (2026-12-31) |
| Production gating, action page, reporter attribution | e2e sections 23-24; local n8n reporter mapping (2026-12-31) |
| n8n notification dispatcher drill (`tools/n8n_dispatch_drill.py`) | PASS - 40 checks: claim, 3 provider outcomes (sent/retry/failed_permanent), outbox state/backoff, no-claim rerun, placeholder guard (n8n 3.7.7 + local WhatsApp stub + live engine, 2026-12-31) |
| Baserow 3.0.3 local API probe | Account/workspace/database/table/field/row create-list-filter-update; database token permissions and read-only enforcement; token check (2026-12-31; synthetic temp instance; schema/projections not built) |

## Documentation conventions

- Use **relative Markdown links** that resolve; link to definitions instead of duplicating them.
- Label the knowledge type: **Verified** (requires an as-of date and a recorded source/run), **Verified locally** (local prototype run recorded in this README's [Local verification record](#local-verification-record-2026-12-29), not pilot/independent validation), **Prior research (source to record)**, **To verify**, **Proposed**, **Draft**, or **Hypothesis**. Proposed behaviour is not a claim that it exists or passed.
- Use ISO dates and the canonical terms in the glossary below. Ticket statuses, events, and roles must match [docs/mvp-scope.md](docs/mvp-scope.md).
- Keep India-first, Asia-ready configuration boundaries (timezone, language, shifts/business hours, categories, criticality, SLA/escalation, notifications, currency) intact: changes later should be configuration, not code forks or per-client servers.

## Glossary

| Term | Meaning |
| --- | --- |
| **Tenant / factory** | A customer organization and one plant/site. Isolation is required between tenants and between factories of one tenant. |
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
| **Outbox** | Durable queue of pending notifications with delivery state, written transactionally by the engine in the same PostgreSQL transaction as the ticket change or escalation firing (implemented locally with per-recipient rows, a dispatch claim/outcome lease interface, the escalation scheduler, and an n8n notification dispatcher workflow tested against a local WhatsApp API stub); real WhatsApp delivery is **To verify**. |
| **PM** | Preventive maintenance: the pilot's asset list plus a checklist/register of due, overdue, and completed items, without an automatic recurrence engine. |
| **Vertical slice** | Narrow local end-to-end implementation of the engine (tenant/factory/asset/ticket creation, transitions, ledger, timeline projection) on synthetic data; implemented and locally verified, not pilot-ready. |
