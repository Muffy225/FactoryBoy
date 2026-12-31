# ADR 0005: Pilot Lifecycle Action Page and ODK Reporter Attribution

- **Status:** Proposed (2026-12-31; implemented and verified locally for the synthetic-data prototype; owner acceptance pending)
- **Date:** 2026-12-31
- **Deciders:** FactoryBoy founder/product owner (to confirm)
- **Related:** [ADR 0002](0002-engine-service.md), [ADR 0003](0003-pilot-decisions.md), [Architecture](../architecture.md), [MVP scope](../mvp-scope.md), [ODK form design](../odk-form-design.md)

## Context

[ADR 0002](0002-engine-service.md) left open which interface captures production lifecycle actions (acknowledge, resolve, verify, still down, reopen) and [ADR 0003](0003-pilot-decisions.md) decision 4 accepted hardened bearer tokens for the pilot without naming an action UI. Candidate interfaces were ODK follow-up forms or Baserow forms/views; neither was validated, and the local slice had no action UI. In addition, the n8n ODK forwarding workflow used one shared engine `operator_reporter` actor and ignored the form's `reporter` code, so every forwarded ticket was attributed to the shared service actor.

## Decision

### 1. Pilot lifecycle action interface: engine-served minimal action page

The engine serves a single dependency-free static page at `GET /action` (embedded HTML, registered in the Rust API, unauthenticated shell with `Content-Type: text/html; charset=utf-8`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, and a restrictive `Content-Security-Policy`). The page holds the user's bearer token only in `sessionStorage` and calls existing authenticated engine endpoints:

- `GET /v1/me` returns only the caller's own `actor_id`, `is_admin`, `is_ingest_service`, and factory memberships.
- `GET /v1/tenants/{tenant_id}/factories/{factory_id}/tickets` lists tickets.
- `POST /v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}/transitions` submits a lifecycle action with `event_id = web:{uuid}`, `expected_status`, `expected_cycle_no`, `occurred_at`, `event_type`, `actor_role`, and `reason` for `ticket.reopened`.

The engine remains the sole writer and the C++ transition module keeps enforcing the status × event × role matrix; the page never bypasses the API. Role-incompatible actions are shown so UAT can demonstrate `403 role_not_allowed`; stale state surfaces `409 stale_ticket_state`. The page requires connectivity; offline breakdown capture stays on ODK Collect. Baserow remains the proposed operational UI/config and read-only projection layer (Workstream C), and an ODK follow-up action form remains a candidate for later offline actions; neither is pre-empted by this pilot page.

### 2. Reporter attribution: optional `reporter` field with an explicit ingest-service actor flag

- The ODK forwarder sends the form's `reporter` value as an optional `reporter` field on `POST /v1/tenants/{tenant_id}/factories/{factory_id}/ingest/odk/submissions`.
- If `reporter` is absent/blank, the ticket and ledger event are attributed to the authenticated token actor (existing behaviour). If `reporter` equals the authenticated actor, attribution stays with that actor.
- If `reporter` differs from the authenticated actor, the authenticated actor must be explicitly flagged as an ingest service (`POST /v1/actors/{actor_id}/ingest-service` / `DELETE ...`, platform admin only) and the reporter code must identify an actor holding `operator_reporter` in that factory; otherwise the request fails (`403 forbidden` or `400 invalid_request`) and no ticket is created. An attributed reporter actor is recorded as `actor_id` with role `operator_reporter` in the event ledger and timeline.
- Reporter codes in the private per-factory `reporters.csv` must be globally unique engine `actor_id` values (factory-prefixed, for example `f1-r01`); the label column remains display text. Onboarding provisions one engine actor per reporter and one ingest-service actor for n8n (both with `operator_reporter` membership).
- Rejected alternative: issuing per-reporter engine tokens to n8n. A local n8n 3.7.7 test confirmed per-item dynamic `Authorization` headers work, but it leaves the question of storing every reporter token in n8n; the single ingest-service actor with engine-side resolution keeps n8n holding one credential and records the same reporter attribution in the ledger.

### 3. Production-mode gating for the pilot

`FB_ENV` selects `development` (default) or `production`; any other value fails startup. In `production`, `FB_BOOTSTRAP_TOKEN` must be unset/empty (a non-empty value fails startup) and the bootstrap endpoint is always disabled; the first platform admin is provisioned with the operator-run `factoryboy-api create-admin <actor_id>` CLI against PostgreSQL, which prints a one-time token. TLS termination at a reverse proxy, restricted network access, and secret-manager storage remain deployment requirements (To verify on the target deployment).

## Consequences

- The pilot gains a concrete lifecycle action interface and per-reporter ledger attribution without adding a new frontend framework, Baserow dependency, or per-reporter n8n secrets.
- The action page is a pilot bridge, not the production UI: it depends on connectivity, exposes only a token-in-browser-tab model, and has no offline queue, session expiry UI, or branded UX. HTTPS is required in production.
- Production identity/SSO/MFA, deployed reverse-proxy TLS, browser/device UAT, and Baserow views remain To verify; [ADR 0003](0003-pilot-decisions.md) decision 4's hardened bearer-token acceptance is narrowed, not replaced.
- The new migration `202612310001_ingest_service.sql` adds `ingest_service_actors`; the ingest endpoint body is extended with optional `reporter` (raw-evidence fields remain rejected).
- Attribution is fixed at first ingest: the idempotency payload digest includes actor and role, so re-forwarding the same `submission_id` with a different `reporter` returns `409 event_id_conflict` and the original attribution stands; correcting attribution needs a new linked submission (correction ingestion not built) or manual handling.

## Validation items

- `FB_ENV` production fail-closed bootstrap, `create-admin` CLI, `/v1/me`, `/action` page contract and role/stale-state errors, and reporter attribution rules: **Verified locally (2026-12-31)** in the root README's [Local verification record](../../README.md#local-verification-record-2026-12-29) (e2e sections 23–24; synthetic data only). The n8n forwarding workflow's `reporter` mapping was verified locally against a mock Central endpoint and the live local engine (2026-12-31; see [integrations/n8n/README.md](../../integrations/n8n/README.md)).
- Target-deployment TLS/reverse proxy, secret manager, production identity provider/SSO/MFA, real browser/mobile UAT, deployed ODK Central reporter values, and per-reporter onboarding codes remain **To verify**.
