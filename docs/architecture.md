# Architecture — Proposed Pilot System

- **Status:** Proposed for the pilot. The engine vertical slice is implemented locally against synthetic data and verified locally (2026-12-29, with 2026-12-30 ticketing read/integrity and directory read/QR addenda; see the [Local verification record](../README.md#local-verification-record-2026-12-29)); it is a localhost-only prototype, and no pilot component or integration is deployed or validated for a pilot.
- **Scope:** Supports the pilot in [mvp-scope.md](mvp-scope.md). Commercial assumptions are in [pilot-offer.md](pilot-offer.md).
- **ADRs:** [0001-stack.md](decisions/0001-stack.md) (Proposed, 2026-12-29; partially superseded by ADR 0002) and [0002-engine-service.md](decisions/0002-engine-service.md) (Proposed, 2026-12-29; engine service and ownership). Terms follow the [glossary](../README.md#glossary).

## Context and data flow

```text
Factory users (operator/reporter, supervisor/technician, owner/manager)
   |  offline breakdown form, QR scan, photo
   v
ODK Collect on devices  ---sync--->  ODK Central
                                     (raw evidence + linked corrections)
                                              |
                                              | creation submissions / events
                                              v
Authorized lifecycle actions              n8n  <---- outbox dispatch loop (later)
(ack, resolve, verify, reopen,       (stateless orchestration;
 still down; interface To verify)      no durable state)
        |                                     |
        | lifecycle commands                  | creation events / outbox dispatch
        v                                     v
   Rust API + C++ transition engine  <----->  WhatsApp Cloud API (outbound only)
   (sole writer of engine-managed state)
        |
        +--> PostgreSQL (canonical: tenants, factories, assets/QR,
        |                 tickets/cycles/history, event_ledger,
        |                 projection outbox, notification outbox later)
        +--> Redis (ephemeral: rate-limit counters, event-result cache; fail-open)
        +--> MongoDB (rebuildable ticket_events timeline projection)
        |
        +--> Baserow (operational UI + non-engine registers/config: PM register,
                      report definitions, recipients, escalation thresholds,
                      business hours; read-only engine-field projections later)
                      ^
                      | read-only reports/exports
                Owner/manager

Optional later: local Ollama AI triage (advisory only, default OFF, deferred for pilot)
```

The diagram is a design proposal, not a claim about a specific integration mechanism. Only the Rust API + C++ engine, PostgreSQL, Redis, and MongoDB parts are implemented locally as a synthetic-data prototype; ODK, Baserow, n8n, WhatsApp, notification paths, and pilot deployments are not built or connected. How submissions and actions reach n8n and the Rust API, how Baserow projections are populated, and which user interfaces capture lifecycle actions are **To verify** (see [verification register](#integration-verification-register)). Ownership details and no-dual-write rules are in [ADR 0002](decisions/0002-engine-service.md#no-dual-write-rules).

## Source-of-truth matrix

| Data or concern | Authoritative owner | Other components | Rule |
| --- | --- | --- | --- |
| Raw submissions, photos, original form data, correction submissions | **ODK Central** | PostgreSQL stores only source references (`source_submission_id` / `source_form_version`, and ODK `instanceID` as a source reference); n8n passes references only | Raw evidence is not automatically immutable. Never silently edit/delete; corrections are new linked submissions. No raw photos or free-text evidence in PostgreSQL or MongoDB. |
| Tenant, factory, asset, QR mapping | **PostgreSQL via Rust API** (sole writer; local engine slice implemented) | Baserow read-only projection later (T17) | No other writer; asset/QR mapping is one-to-one and never reused. |
| Current ticket/cycle state, status, timestamps, cycle number, cycle history | **PostgreSQL via Rust API**; the C++ module validates transition, role, and cycle rules | Baserow shows read-only projections for engine-managed fields later; reports read from Baserow views and engine read models | Only the Rust API mutates state; `Closed` is a derived reporting label only. Direct Baserow status/cycle edits are disabled before projections. |
| Processed event IDs, payload digest, outcomes, and transition audit trail | **PostgreSQL `event_ledger`** (append-only, written by the Rust API in the same transaction as the state change) | n8n has no durable business state or ledger; execution logs are not relied on as state | Every unique `event_id` has one ledger record; replay returns the recorded outcome; same ID with a different payload is a conflict with no mutation. |
| PM register, report definitions, recipients, escalation thresholds, business hours, non-engine tenant/factory configuration, operational users/role mapping | **Baserow** (unchanged) | Engine reads configuration only where needed later; ODK form options may be generated from it | Configuration changes are recorded with actor and time (mechanism To verify). Identity/auth resolution is separately unresolved. |
| Ticket timeline read model | **MongoDB** (`ticket_events`), rebuildable projection | Fed from the PostgreSQL transactional outbox by idempotent upsert on `event_id` | Never consulted for transitions, authorization, or idempotency; safe to drop and rebuild. |
| Rate-limit counters and event-result cache | **Redis**, ephemeral | Engine reads/writes only after commit or for counters | No locks; fail-open; loss never changes canonical state. |
| Pending notifications, retry state, dispatch errors (**later; out of the vertical slice**) | **PostgreSQL notification outbox** (written in the same transaction as the ticket change) | n8n dispatches; WhatsApp Cloud API accepts/sends messages | A ticket transition never rolls back because a notification fails. `Sent` means provider accepted the request, not proof of reading/delivery. |
| Notification delivery/read receipts | **To verify** (provider-side status) | Outbox may store receipt fields if available | Do not claim guaranteed delivery; use manual fallback on failure. |
| Orchestration definitions (n8n workflows) | **n8n** (future export/versioning location to establish) | No durable business state; calls the Rust API for lifecycle actions and dispatches outbox rows | Workflow retries must be safe because all effects are idempotent. |
| Identity, authentication, role mapping | **Production: Unresolved; To verify.** Local prototype slice: PostgreSQL `actors`/`actor_tokens`/`factory_memberships` via Rust API (T3 local subset, Verified locally) | Local slice authenticates opaque bearer tokens (SHA-256 stored) and resolves per-factory memberships; no production identity provider/session/MFA or Baserow auth; `actor_id`/`actor_role` body fields are optional assertions/selectors | Production identity/auth provider and role governance must be resolved before any non-local or real-customer use (T3). |
| Secrets and credentials | Approved secret store/environment outside this repo (To establish) | Components receive only scoped credentials | Never in docs, config examples, logs, or exports committed to Git. |

## IDs, idempotency, and event ledger contract

### Identifiers

| ID | Purpose and rule |
| --- | --- |
| `tenant_id` | Opaque stable ID for a customer organization. Present on every tenant-owned row. |
| `factory_id` | Opaque stable ID for one plant/site within a tenant. Present on factory-scoped rows. |
| `asset_id` | Stable asset ID mapped one-to-one with a QR label; never reused for another asset. |
| `ticket_id` | Stable ticket ID assigned at creation and retained across all cycles and reopens. |
| `cycle_no` | Integer starting at 1 for the first work cycle, incrementing by exactly one on each entry to `Reopened`. |
| `event_id` | Durable, globally unique ID generated per distinct action/event (for example, creation, acknowledge, resolve, verify, still-down, reopen, escalation). Never reused for a different action or payload. |
| `source_submission_id` | ODK `instanceID` or other source reference for the submission that carried the action, if any. An ODK `instanceID` alone identifies only that raw submission; it is **not** sufficient as the event identity for later lifecycle actions. |
| `outbox_id` | Unique ID for a notification outbox row. |

In the local engine slice, tenant/factory/asset/ticket IDs are opaque UUIDs generated by the Rust API, while `event_id` is caller-supplied and validated (`1–200` characters of `[A-Za-z0-9._:-]`). Exact generation locations for pilot integrations remain **To verify**; IDs must guarantee uniqueness and survive replay. Create, replays of the same action, and distinct later actions must be distinguishable. An ODK `instanceID` may seed the creation event ID only; every later action gets a new `event_id`.

### Event contract

Every state-affecting event carries at least:

`event_id`, `event_type`, `tenant_id`, `factory_id`, `ticket_id` (for lifecycle events), `asset_id` (for creation), `actor_id`, `actor_role`, `occurred_at` (with timezone/UTC), optional `source_submission_id`, `reason`/payload fields needed for the transition, `schema_version`, and expected current `status`/`cycle_no` for lifecycle transitions.

Event types map to the canonical workflow in [mvp-scope.md](mvp-scope.md#events-and-allowed-transitions):

- `ticket.created` → `New`, cycle 1
- `ticket.acknowledged` → `Acknowledged`
- `ticket.resolved` → `Resolved`
- `ticket.verified` → `Verified`
- `ticket.still_down` → `Reopened` (reason `still_down`, cycle +1)
- `ticket.reopened` → `Reopened` (reason `failed_verification` or `recurrence`, cycle +1)
- `notification.escalated` is an internal orchestration event for the single escalation rule; it must be uniquely keyed per ticket and cycle so it cannot enqueue duplicate escalations.

Derived/report labels such as `Closed` are never events or statuses.

### Processing and deduplication

1. **Validate** schema, tenant/factory, and authorized role. For the pilot, production configuration and identity resolution are **To verify** (Baserow config and production auth do not exist yet); the local slice requires a bearer token, derives `actor_id` from the authenticated actor, resolves an authorized role from the actor's factory memberships (optional `actor_id`/`actor_role` body fields are only an assertion/selector), and validates strict JSON schema and tenant/factory scoping.
2. **Claim/dedupe by `event_id` before side effects.** `event_id` is the primary key of PostgreSQL `event_ledger`. If the event ID already exists, return the recorded outcome without changing ticket state or creating notifications. If the same `event_id` arrives with a different payload digest, return `409 event_id_conflict` and change nothing.
3. **Check transition:** current status, expected cycle, and role must permit the event. The C++ pure module owns the transition/role/cycle decision; invalid transitions are rejected without state mutation.
4. **Apply atomically:** ticket/cycle changes and the ledger record commit in one PostgreSQL transaction; in the local slice the projection-outbox row commits in the same transaction. Later, any notification outbox rows join the same transaction. A replay of the same event ID returns the prior result without duplicating state, cycles, ledger rows, or notifications.
5. **Enqueue, don't send inline (later; out of the vertical slice):** state transitions create notification outbox rows in PostgreSQL keyed uniquely by `(event_id, purpose, recipient)` (or an equivalent enforced dedupe key). Notification dispatch is a separate idempotent step.
6. **Ledger is append-only:** store `event_id`, scope IDs, event type, ticket/cycle reference, actor and role, source submission reference, timestamps, payload digest, outcome (`applied` or `rejected`), rejection code, result summary/recorded response body, linked outbox IDs (composite IDs later), and schema version. Applied and rejected records are never edited or deleted (enforced by PostgreSQL triggers); corrections add new events/submissions.

**Transactional dependency (T12; Verified locally 2026-12-29):** PostgreSQL enforces `event_id` uniqueness and commits ticket/cycle state, the ledger row, and projection-outbox rows atomically; concurrent duplicate `event_id` requests resolve to one effect and a recorded outcome (tested with concurrent identical creation, identical transition, and distinct legal transitions). Optimistic checks on `status`/`cycle_no` alone do not prevent concurrent duplicate processing. Baserow is not the dedupe authority.

## Notification outbox, retry, and failure

**Proposed for the pilot; not part of the engine vertical slice.** Outbox rows live in **PostgreSQL** and are written in the same transaction as the ticket change; n8n remains the stateless dispatcher.

- **Purposes in pilot:** new/reopened ticket notification to the maintenance supervisor (or configured recipient); escalation notification to the configured escalation contact. Additional notification types need explicit scope approval.
- **Flow:** ledgered event + ticket change + outbox row(s) in one PostgreSQL transaction → outbox dispatcher in n8n → WhatsApp Cloud API → delivery state recorded. The ticket transition never waits on WhatsApp and is never rolled back by a messaging failure.
- **Outbox states (proposed):** `Pending` → `Claimed` → `Sent`; retryable failures move to `RetryScheduled` (or back to `Pending`) with `attempt_count`, `next_attempt_at`, and sanitized `last_error`; exhausted or non-retryable failures become `FailedPermanent`; missing/invalid opt-in becomes `Blocked` and triggers manual fallback. Exact retry counts and backoff are configured and tested during setup.
- **Idempotency:** at most one active outbox row per event/purpose/recipient via a unique dedupe key in PostgreSQL. A replay or reconciliation scan must not create a second row. If a provider call times out after the provider may have accepted it, duplicate messages are possible unless the provider supports idempotency; this limitation is **To verify** and must be handled in the manual procedure.
- **Failure visibility:** support and owner summary can see stuck, failed, and blocked notifications with ticket references. Raw phone numbers are restricted; phone numbers are resolved from authorized recipient records at dispatch, not placed in URLs or logs.
- **Manual fallback:** if dispatch fails or opt-in is missing, the [runbook](runbook.md) fallback is used so acknowledgement/resolution/verification can still be recorded through an approved path. Notification failure must never be hidden by marking it `Sent`.

## Escalation (one rule)

**Rule:** If a ticket's current cycle is still unacknowledged (`New` or `Reopened`) after the factory-configured threshold measured during that factory's business hours (using its timezone and holiday calendar), enqueue **one** escalation notification for that cycle to the configured escalation contact (primary, with a backup contact if provided). No multi-level or time-based escalation chain exists in the pilot.

- The threshold, business hours, holidays, and contacts are per-factory configuration set at onboarding; no universal default is assumed.
- Dedupe key includes ticket and cycle (`ticket_id`, `cycle_no`, escalation purpose), so repeated evaluation or a new cycle re-arms escalation exactly once.
- If the ticket is acknowledged before dispatch, cancel/suppress the pending escalation. If notification dispatch fails, the outbox retry path and manual fallback apply.
- The evaluation trigger, schedule, and business-hours computation are **To verify** before build.

## Tenant isolation and configuration boundaries

- Every tenant-owned record carries `tenant_id` and `factory_id`. Queries, views, exports, credentials, form access, and notification recipients are scoped to the requesting tenant/factory.
- **Isolation approach To verify:** confirm how PostgreSQL/Rust API scoping (tenant/factory predicates, Redis key namespaces, MongoDB document scoping), Baserow (workspace/database/table permissions or row filters), ODK Central (projects/forms/app users), n8n (workflow/credential scoping), and hosting access separate tenants. A cross-tenant denial test is a go-live gate; row filters alone are not assumed sufficient.
- No shared WhatsApp sender or phone-number list may leak across factories without explicit configuration. Separate pilot instances/tenants must not be able to read each other’s evidence, ledger, outbox, timeline, or reports.
- **Per-factory configuration in Baserow (non-engine):** timezone; language (one configured language in the pilot); shifts/business hours and holidays; asset categories; criticality levels; SLA/escalation threshold and contacts; notification settings, recipients and opt-in status; currency (INR default, stored with records); repeat-breakdown lookback; PM checklist/register settings. Engine-managed asset/ticket state is scoped in PostgreSQL and projected read-only to Baserow later.
- The configuration model is India-first and Asia-ready: adding a new Asian locale/timezone/currency/business calendar should be configuration, not a code change. The pilot does not claim multi-country or multi-language delivery; those remain deferred.

## Engine service (Rust API + C++ transition engine)

**Status: ownership and no-dual-write rules are Proposed in [ADR 0002](decisions/0002-engine-service.md); the local synthetic-data vertical slice is implemented and Verified locally (2026-12-29, plus the 2026-12-30 ticketing read/integrity and directory read/QR addenda; see the [Local verification record](../README.md#local-verification-record-2026-12-29)) for T11-T16 and the T3 local prototype auth subset. It is not a pilot system.**

- **Rust API:** sole writer for tenant/factory/asset/QR mapping, tickets, cycles, timestamps, `event_ledger`, and (prototype auth) actors/tokens/memberships (all in PostgreSQL). Owns HTTP/JSON, bearer-token authentication, IDs, time, database transactions, idempotency, Redis counters/cache, and projection dispatch. Implemented locally in `engine/crates/{api,core,infra,engine-ffi}`.
- **C++ transition module:** pure linked module behind a versioned C ABI using fixed-width integers; no STL, allocation, exceptions, RTTI, I/O, IDs, or clock across the boundary. Owns the transition matrix (status × event × role) and cycle arithmetic (`cycle_no` starts at 1, increments only on entry to `Reopened`). Rust and C++ agree on the exhaustive matrix in the local slice (T16, Verified locally).
- **PostgreSQL:** canonical engine-managed state, append-only `event_ledger` (`event_id` primary key, trigger-enforced against `UPDATE`/`DELETE`/`TRUNCATE`), transactional projection outbox, prototype auth tables (`actors`, `actor_tokens` with SHA-256 hashes only, `factory_memberships`), and later the notification outbox (not built). Migrations and concurrent duplicate `event_id` behaviour are Verified locally (T12).
- **Redis:** ephemeral only — fixed-window rate-limit counters and applied-event result cache. No locks; engine fails open on Redis failure (T13, Verified locally).
- **MongoDB:** rebuildable `ticket_events` timeline projection fed from the PostgreSQL transactional outbox via idempotent upsert on `event_id` (T14, Verified locally). Never used for transitions, auth, or idempotency; no raw photos, free-text evidence, phone numbers, or secrets.
- **Baserow:** owner of PM register, report definitions, recipients, escalation thresholds, business hours, and non-engine config (not built); read-only projections of engine-managed fields and frozen direct edits are deferred deployment cutover work (T17, To verify).
- **Prototype auth in the slice (T3 local subset; Verified locally):** opaque bearer tokens (only SHA-256 hashes stored), platform-admin API for tenants/factories/assets/actors/memberships, optional local bootstrap secret (`FB_BOOTSTRAP_TOKEN`), token-derived `actor_id`, and per-factory role memberships for lifecycle actions and scoped reads. **Not production auth:** no identity provider, sessions/SSO/MFA, TLS, or production role mapping; localhost only, synthetic data only, not a pilot system (T3 production scope and T17 integrations remain To verify).

### Engine service vertical slice (implemented locally; verified locally)

The slice is a local standalone prototype (localhost; prototype bearer-token auth; synthetic data), **implemented and verified locally on 2026-12-29 with 2026-12-30 ticketing read/integrity and directory read/QR addenda**; commands, outcomes, environment, and observed image digests are in the [Local verification record](../README.md#local-verification-record-2026-12-29). Request and response bodies are strict JSON; unknown fields are rejected with `400 invalid_request`; unknown query parameters or invalid query values are rejected with `400 invalid_request`. `GET /healthz` and `GET /readyz` are unauthenticated; every other `/v1/*` route requires `Authorization: Bearer <token>` and returns `401 unauthenticated` when missing, unknown, or revoked.

| Method and path (implemented) | Purpose and local behaviour |
| --- | --- |
| `GET /healthz` | Liveness check with no database calls. Returns `{"status":"ok","service":"factoryboy-engine","engine_abi_version":1}`. |
| `GET /readyz` | Readiness check. Components `engine`, `postgres`, `redis`, and `mongo` report `ok` or `unavailable`; `200` with `status:"ok"` when all are ok, `200` with `status:"degraded"` when only Redis/Mongo are unavailable, and `503` with `status:"unavailable"` when the engine ABI check or PostgreSQL fails. |
| `POST /v1/auth/bootstrap` | Local-only admin provisioning. Requires `Authorization: Bearer <FB_BOOTSTRAP_TOKEN>` (constant-time compared); unset env returns `403 bootstrap_disabled`, wrong/missing secret returns `401 unauthenticated`. Body `actor_id` plus optional `display_name`; ensures that actor is a platform admin (`is_admin: true`), revokes its existing tokens, and returns `200` with `{actor, token}` once. Not exercised by the Compose e2e run because Compose sets the dev default. |
| `POST /v1/actors` | Platform admin only. Body `actor_id` (unique), optional `display_name`, optional `is_admin` (default false). Returns `201` with `{actor, token}` (token shown once); duplicate actor is `409 actor_exists`; non-admin is `403 forbidden`. |
| `POST /v1/actors/{actor_id}/tokens/rotate` | Platform admin only. Revokes the actor's active tokens and returns `{actor_id, token}` once; unknown actor is `404 not_found`. |
| `POST /v1/actors/{actor_id}/tokens/revoke` | Platform admin only. Revokes all active tokens and returns `{actor_id, revoked_tokens}`; unknown actor is `404 not_found`. |
| `GET /v1/actors/{actor_id}/memberships` | Platform admin only. Returns `{actor_id, memberships[]}`. |
| `POST /v1/tenants/{tenant_id}/factories/{factory_id}/memberships` | Platform admin only. Body `actor_id`, `role`; idempotently assigns the role in that factory scope and returns `200` with `{membership, created}`; unknown actor/factory is `404 not_found`. |
| `DELETE /v1/tenants/{tenant_id}/factories/{factory_id}/memberships/{actor_id}/{role}` | Platform admin only. Removes one role membership; returns `200` with `{removed:true}`, `404 not_found` when absent, or `400 invalid_request` for an unknown role name. |
| `POST /v1/tenants` | Platform admin only. Create a tenant (`name`). Returns `201` with the tenant record. |
| `POST /v1/tenants/{tenant_id}/factories` | Platform admin only. Create a factory (`name`, `timezone`, `language`, optional `currency`; defaults to `INR`, three ASCII letters; timezone/language are not semantically validated). Returns `201`. |
| `POST /v1/tenants/{tenant_id}/factories/{factory_id}/assets` | Platform admin only. Create an asset (`name`, optional `description` up to 500 chars, `line`, `location`, `criticality`, `qr_code` unique per factory). Returns `201`; duplicate QR is `409 qr_code_conflict`. |
| `GET /v1/tenants` | Platform admin only (`403 forbidden` otherwise). List tenants ordered by `created_at DESC, id DESC`. Query parameters: optional `limit` (1-100, default 50), optional opaque `cursor` from a previous `next_cursor`; unknown/invalid parameters return `400 invalid_request`. Returns `{"tenants":[...], "next_cursor": string|null}` of tenant records (`id`, `name`, `created_at`). |
| `GET /v1/tenants/{tenant_id}` | Platform admin only. Returns the tenant record (`id`, `name`, `created_at`); unknown or invalid UUID handling is `404 not_found` / `400 invalid_request`. |
| `GET /v1/tenants/{tenant_id}/factories` | Platform admin only. Unknown tenant is `404 not_found`. Same `limit`/`cursor` rules and ordering as tenant list. Returns `{"factories":[...], "next_cursor": string|null}` of factory records (`id`, `tenant_id`, `name`, `timezone`, `language`, `currency`, `created_at`). |
| `GET /v1/tenants/{tenant_id}/factories/{factory_id}` | Requires a factory membership or platform admin (`403 forbidden` otherwise; unknown tenant/factory pair is `404 not_found` checked before membership). Returns the factory record. |
| `GET /v1/tenants/{tenant_id}/factories/{factory_id}/assets` | Requires a factory membership or platform admin (`403 forbidden` otherwise; unknown factory is `404 not_found`). Same `limit`/`cursor` rules and ordering as tenant list. Returns `{"assets":[...], "next_cursor": string|null}` of asset records (`id`, `tenant_id`, `factory_id`, `name`, `description`, `line`, `location`, `criticality`, `qr_code`, `created_at`). |
| `GET /v1/tenants/{tenant_id}/factories/{factory_id}/assets/{asset_id}` | Requires a factory membership or platform admin (same `404`/`403` order as asset list). Returns the asset record; an asset from another tenant/factory or an unknown UUID is `404 not_found`; invalid UUID is `400 invalid_request`. |
| `GET /v1/tenants/{tenant_id}/factories/{factory_id}/assets/by-qr` | Requires a factory membership or platform admin (same `404`/`403` order). Required query parameter `qr_code` is trimmed to 1-200 characters and matched exactly (case-sensitive) within the factory; returns the asset record or `404 not_found`. Missing/empty/whitespace/overlong `qr_code` or unknown parameters return `400 invalid_request`. |
| `POST /v1/tenants/{tenant_id}/factories/{factory_id}/tickets` | Requires a factory membership (unknown factory is `404 not_found`; no membership is `403 forbidden`). Create a ticket in `New`, cycle 1. Body: `event_id`, `asset_id`, optional `actor_id`/`actor_role`, `occurred_at`, optional `source_submission_id`, `source_form_version`. `actor_id` comes from the token; a provided `actor_id` must match it and `actor_role` must be a held role in that factory (auto-selected when the actor holds exactly one role; required when multiple; `400 invalid_request` otherwise). First apply returns `201`; an identical replay returns `200` with `replayed:true` and header `Idempotent-Replay: true`. A new `event_id` reusing a `source_submission_id` already recorded for a `ticket.created` event in the same factory returns `409 source_submission_conflict` with no mutation; another factory may reuse the reference. |
| `POST /v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}/transitions` | Requires a factory membership (same `404`/`403` rules) and resolves the actor/role as for ticket creation. Apply a lifecycle event (`ticket.acknowledged`, `ticket.resolved`, `ticket.verified`, `ticket.still_down`, `ticket.reopened`) through the C++ transition rules and one PostgreSQL transaction. Body adds `expected_status`, `expected_cycle_no` (1–2147483647), optional `reason` (required as `failed_verification` or `recurrence` only for `ticket.reopened`; otherwise absent/null). Returns `200` with `event_id`, `outcome:"applied"`, `replayed`, and `ticket`. |
| `GET /v1/tenants/{tenant_id}/factories/{factory_id}/tickets` | Requires a factory membership or platform admin (`403 forbidden` otherwise; unknown factory is `404 not_found`). List tickets in the factory ordered by `created_at DESC, id DESC`. Query parameters: optional `status` (one of the five canonical statuses; `Closed` is rejected), optional `asset_id` (UUID), optional `limit` (1–100, default 50), optional opaque `cursor` from a previous `next_cursor`. Unknown or invalid parameters return `400 invalid_request`. Returns `{"tickets":[...], "next_cursor": string|null}`; each summary has `id`, `tenant_id`, `factory_id`, `asset_id`, `status`, `cycle_no`, `version`, `created_at`, and `updated_at` (no cycle history). |
| `GET /v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}` | Requires a factory membership or platform admin (`403 forbidden` otherwise). Read the canonical ticket snapshot from PostgreSQL: `id`, `tenant_id`, `factory_id`, `asset_id`, `status`, `cycle_no`, `version`, `created_at`, `updated_at`, and `cycles[]` (`cycle_no`, `opened_at`, `acknowledged_at`, `resolved_at`, `verified_at`, `ended_at`, `ended_reason`). |
| `GET /v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}/timeline` | Requires a factory membership or platform admin (`403 forbidden` otherwise). Read the derived MongoDB timeline `{ticket_id, derived:true, events[]}`. Each event carries `event_id`, `tenant_id`, `factory_id`, `ticket_id`, `cycle_no`, `event_type`, `actor_id`, `actor_role`, `occurred_at`, `recorded_at`, `reason`, `source_submission_id`, `source_form_version`, `schema_version`, and `derived`. May lag briefly after a command; returns `503 dependency_unavailable` (`details.component: "mongo"`) when MongoDB is unavailable. |

Directory reads: list endpoints share the keyset cursor format `v1.<unix_micros>.<uuid>`, `limit` 1-100 (default 50), ordering `created_at DESC, id DESC`, and response shape `{<items>: [...], "next_cursor": string|null}`. Tenant list/detail and factory list are platform-admin only; factory detail, asset list/detail, and QR lookup require a factory membership or platform admin. QR values are unique per factory via the existing `UNIQUE (tenant_id, factory_id, qr_code)` constraint; the same QR value may identify different assets in different factories. Unknown query parameters are rejected by the strict query extractor.

Validation and errors: `event_id` is 1–200 characters of `[A-Za-z0-9._:-]`; `actor_id` is 1–200 characters without control characters or whitespace; `actor_role` is `operator_reporter`, `supervisor_technician`, or `owner_manager`; `occurred_at` is strict RFC 3339 with a timezone offset; names are trimmed to 1–200 characters. Event-time integrity: `occurred_at` more than 300 seconds after the server receive time is rejected with `400 invalid_request` on creation and transitions; a lifecycle transition must also use an `occurred_at` at or after the latest timestamp already recorded in the current cycle (equality allowed). Invalid timestamps are not ledgered; domain state rejections (such as `stale_ticket_state` or `invalid_transition`) still take precedence over the timestamp ordering check. Error bodies are `{"error":{"code","message","details":{...}}}` with codes `invalid_request` (400; also 405 for method not allowed), `unauthenticated` (401), `forbidden` / `bootstrap_disabled` / `role_not_allowed` (403), `not_found` (404), `actor_exists` / `qr_code_conflict` / `event_id_conflict` / `source_submission_conflict` / `stale_ticket_state` (409), `invalid_transition` (422), `rate_limited` (429 with `Retry-After`), `dependency_unavailable` (503), and `internal_error` (500).

Idempotency and ledger (T12, Verified locally): PostgreSQL `event_ledger` has `event_id` as primary key and is append-only (DB triggers reject `UPDATE`, `DELETE`, and `TRUNCATE`); state changes, the ledger row, and the projection-outbox row commit in one transaction. The ledger stores scope IDs, ticket/cycle reference (`cycle_no` is the resulting cycle applied or current at a rejected attempt), event type, actor/role, source references, timestamps, payload digest, `outcome` (`applied`/`rejected`), rejection code, and the recorded response body. Domain rejections on transitions (`stale_ticket_state`, `invalid_transition`, transition `role_not_allowed`) are ledgered as `rejected` and replay with their recorded status/error; malformed requests (`400`), timestamp-validation rejections (`400`), scoping misses (`404`), and ticket-creation role rejections (`403` before a ticket exists) are not ledgered. Same `event_id` with a different payload digest is `409 event_id_conflict` with no mutation. A partial unique index on `event_ledger (tenant_id, factory_id, source_submission_id)` for `ticket.created` events enforces one creation per source submission per factory; a new `event_id` reusing the source reference returns `409 source_submission_conflict` with no mutation, while the same `event_id` still replays or conflicts by digest. PostgreSQL CHECK constraints require ticket/cycle timestamps to be monotonic (`updated_at >= created_at`; `acknowledged_at >= opened_at`; `resolved_at` requires and follows `acknowledged_at`; `verified_at` requires and follows `resolved_at`; `ended_at` follows the latest cycle timestamp).

Ephemeral and derived stores: Redis provides fixed 60-second window counters keyed `fb:v1:rl:{scope}:{unix_minute}` (`scope` is the tenant UUID for `/v1/tenants/{uuid}` paths, otherwise `global`; default 120/minute via atomic Lua `INCR` + first-hit `EXPIRE`) and an applied-event result cache `fb:v1:event-result:{event_id}` (default TTL 300s, digest-checked, never authoritative); both fail open on Redis errors. The MongoDB `ticket_events` collection is fed asynchronously from PostgreSQL `projection_outbox` by a worker claiming rows individually with `FOR UPDATE SKIP LOCKED`, upserting idempotently by `_id = event_id` (`$setOnInsert`), and isolating failures per row so one bad row does not block others; BSON dates have millisecond precision.

Auth scope (T3 local subset, Verified locally): `/v1/*` requires a bearer token backed by PostgreSQL `actors`/`actor_tokens` (opaque `fb_` + 64 hex; only SHA-256 hash stored; revoked tokens rejected). Platform admins (bootstrapped locally via `FB_BOOTSTRAP_TOKEN`, or created by an admin) manage tenants, factories, assets, actors, tokens, and factory memberships. Lifecycle requests require a factory membership; the server derives `actor_id` from the token, validates an optional body `actor_id` against it (checked before role parsing), resolves the role from the actor's memberships (optional `actor_role` must be held; single role auto-selected; multiple roles require explicit selection), and includes actor/role in the payload digest so a different token on the same `event_id` conflicts. Reads require a factory membership or platform admin for factory detail, asset list/detail, QR lookup, ticket list, ticket snapshot, and timeline; tenant list/detail and factory list are platform-admin only. Factory-scoped reads require the factory to exist (`404 not_found` before the membership check) and validate query parameters only after authorization. This is **not production authentication**: there is no identity provider, session/SSO/MFA, TLS, or production role governance; the bootstrap secret is a local dev control. There is no lifecycle action UI, ODK/Baserow/n8n/WhatsApp integration, notification outbox, escalation, PM register, or reporting in the slice. Local run commands are recorded in the [README](../README.md#operating-the-kit-now).

## Security, privacy, and retention

- **India-first hosting:** production data is intended for an India-region deployment. Actual VPS/provider, subprocessors, and any cross-border data flow are **To verify** before real customer data.
- **DPDP Rules 2025 (phased):** consent/notice, purpose limitation, retention, access control, and data-processing agreements are addressed now; this document is not legal advice and makes no compliance claim. Counsel review is required before onboarding a paying customer or collecting personal data.
- **Minimum data:** collect only what the workflow needs. Photos and free-text can contain people, whiteboards, or customer information; train users to avoid unnecessary personal data. Phone numbers and user records are access-controlled.
- **Access:** least-privilege per role; unique named accounts where supported; MFA, encryption in transit/at rest, log redaction, and session controls are **To verify** against selected versions. Shared credentials are prohibited. The local slice's prototype bearer tokens are not a production access-control implementation and must not be exposed beyond localhost.
- **Secrets:** stored in an approved secret manager/environment outside Git, scoped per component, rotated per [runbook](runbook.md). Never placed in docs, templates, form fields, workflow notes, or error messages.
- **Retention:** a documented per-customer schedule and DPA are agreed before go-live, covering ODK evidence, PostgreSQL engine records and ledger, MongoDB timeline projection (same retention as PostgreSQL tenant/ticket data), Redis ephemeral data, Baserow records, logs, backups, and exports. At pilot exit, return/export and delete customer data within the agreed period, including backups where feasible; legal hold exceptions are documented. Default durations are **To verify** with counsel/customer.
- **Incident handling:** use placeholder contacts in the runbook; preserve evidence, revoke exposed credentials, notify per agreement/legal requirements, and record lessons. Do not publish customer details.

## Deployment topology

- **Proposed pilot topology:** an India-region Docker VPS hosts self-hosted ODK Central, Baserow, n8n, and the Rust/C++ engine service with their required data stores (PostgreSQL, Redis, MongoDB, and Baserow/ODK/n8n stores) and media storage. Optional Ollama is **off** and not deployed for the pilot. WhatsApp Cloud API is an external provider.
- **Vertical slice (local only; implemented and Verified locally):** Docker Compose for PostgreSQL, Redis, and MongoDB plus the Rust API/C++ engine; not a pilot deployment and not exposed beyond localhost. Local image build, healthchecks, startup, and API readiness are Verified locally for this synthetic-data stack (T15; see the [Local verification record](../README.md#local-verification-record-2026-12-29)); re-verify on the target deployment before any non-local use.
- **Not proposed:** per-client servers, on-premise factory hardware, PLC/sensor gateways, or custom client software. Factory users run ODK Collect (and receive WhatsApp) on phones/tablets available at the plant; device ownership and minimum OS/browser support are **To verify**.
- **Onboarding is remote:** configure the factory, print and courier QR labels, guide on-site label placement, remote training, and remote UAT. Label specification/durability and courier lead time are confirmed at onboarding.
- Public endpoints, TLS, DNS, reverse proxy, firewall, SMTP/email, and exact container images/versions are implementation details **To verify**; no URLs, endpoints, or commands are assumed here. A UAT/test configuration separate from production data is required.

## Backup, restore, and export

- **Back up:** PostgreSQL engine database (canonical tenants, factories, assets, tickets/cycles, event ledger, projection outbox, and later notification outbox), Baserow database (non-engine config, PM register, report views, and projections), ODK Central database and uploaded media/attachments/forms, n8n workflow definitions, and required non-secret configuration. Back up MongoDB `ticket_events` projection as well, though it is rebuildable from PostgreSQL. Secrets are recovered via the approved secret store, not plain backups.
- **Controls (To verify and schedule before go-live):** encrypted backups in an India-region location, restricted access, automated success/failure monitoring included in daily checks, defined retention, and agreed RPO/RTO. No default schedule or duration is assumed.
- **Restore:** test a full restore into an isolated environment before the first go-live and after material changes. Verify tickets, cycles, ledger IDs, outbox/projection state, evidence links/media, configuration, and reports; rebuild the MongoDB projection from PostgreSQL where needed. Record date, scope, result, and gaps.
- **Export/exit:** before or at pilot exit, provide ODK submissions and media with correction links, PostgreSQL engine data (tenants, factories, assets, tickets/cycles, ledger), Baserow tables/views/configuration (CSV/JSON or equivalent verified export), and reports. Verify export completeness and readability without n8n; return/delete per the agreed retention schedule. Export methods are **To verify**.

## Integration verification register

`Verified locally` is reserved for claims recorded in the root README's [Local verification record](../README.md#local-verification-record-2026-12-29) from the local synthetic-data prototype runs on **2026-12-29** and the **2026-12-30** ticketing and directory read/QR addenda; it is local-only evidence, not pilot validation, independent validation, or a production security assessment, and does not validate pilot integrations, vendor licences/pricing, security, or legal/DPDP obligations. `Verified` remains reserved for claims with a traceable primary source (none yet). V1–V6 are prior research as of **2026-12-29**, not tests of the selected versions, and need a source recorded before external reliance. T11–T16 cover the local engine slice in [ADR 0002](decisions/0002-engine-service.md) and are **Verified locally** for the synthetic-data prototype only; T3's **local prototype subset** (bearer-token auth, actor/token/membership admin API, and lifecycle endpoints using token-derived actor/role) is also **Verified locally**, while production identity/auth, production role governance, and the ODK/Baserow lifecycle action interfaces remain **To verify**. T17 and all pilot integration items (T1–T10) remain **To verify**. Recheck selected versions before reliance; owners are roles/placeholders to assign.

| ID | Claim or dependency | Status | Owner | Needed before |
| --- | --- | --- | --- | --- |
| V1 | ODK Central is Apache-2.0 and supports OData. | Prior research (2026-12-29; source to record) | Founder / architecture | Record source before external claims. |
| V2 | ODK Collect supports offline forms, QR/barcode scanning, and photos. | Prior research (2026-12-29; source to record) | Founder / architecture | Record source before external claims. |
| V3 | Baserow core is MIT-licensed. | Prior research (2026-12-29; source to record) | Founder / architecture | Record source before external claims. |
| V4 | n8n is fair-code under the Sustainable Use License, not OSI open source. | Prior research (2026-12-29; source to record) | Founder / legal | Licence review before commercial reliance. |
| V5 | Ollama is MIT-licensed with a local REST API. | Prior research (2026-12-29; source to record) | Engineering | Any AI enablement (not pilot). |
| V6 | WhatsApp service-message pricing changed 1 Oct 2026: free up to 1,000 service messages per business number per month; templates are charged. | Prior research (2026-12-29; source to record) | Founder | Confirm India rates with provider before quoting or messaging. |
| T1 | ODK Central auth/API behaviour, limits, trigger/polling/export integration, and backup/restore of database plus media. | To verify | Engineering | Before ingestion build; before go-live. |
| T2 | Target ODK Collect version: QR scan/prefill behaviour, offline photo upload, identifiers exposed to workflow, and form correction linkage. | To verify | Engineering | Before form deploy and UAT. |
| T3 | Lifecycle action interface and actor/role authentication for acknowledge, resolve, verify, reopen, and still-down actions (candidate approaches: ODK follow-up forms or Baserow forms/views; neither validated). Local prototype subset: bearer-token auth + `actors`/`actor_tokens`/`factory_memberships` admin API + lifecycle API with token-derived actor/role is **Verified locally**, not production identity/auth or a validated action UI. | To verify (production identity/auth and interfaces); local prototype subset Verified locally (2026-12-29; recorded in [README](../README.md#local-verification-record-2026-12-29)) | Product / engineering | Production identity/auth and interfaces before workflow build and UAT; local prototype does not close T3. |
| T4 | Baserow auth/API behaviour, limits, read-only projection/upsert semantics, tenant isolation, and export/restore. (`event_id` uniqueness and dedupe authority are in PostgreSQL; see T12.) | To verify | Engineering | Before projection/cutover build; before go-live. |
| T5 | n8n auth/API behaviour, trigger/retry/error-execution semantics, execution-log PII handling, workflow export, and credential scoping. | To verify | Engineering | Before workflow build; before go-live. |
| T6 | Event ingress from ODK/lifecycle interfaces into n8n and the Rust API, delivery guarantees, and duplicate/retry behaviour. | To verify | Engineering | Before build. |
| T7 | WhatsApp Cloud API template approval, opt-in capture, India pricing/rates, messaging limits, delivery receipts, and ambiguous-timeout behaviour. | To verify | Founder / engineering | Before messaging setup and cost sign-off. |
| T8 | Consistent or recoverable writes across Baserow tables if multi-table transactions are unavailable. | To verify | Engineering | Before go-live. |
| T9 | India-region VPS availability, costs, capacity, backup location, and DPDP/DPA/consent/retention review. | To verify | Founder / legal | Before any customer data or payment. |
| T10 | Ollama hardware/model performance, latency, data handling, and off-switch. | To verify | Engineering | Before any AI enablement (not pilot). |
| T11 | Rust workspace crate versions/toolchain linking the built binary (`cargo build` and tests passed locally; crate versions recorded in the [Local verification record](../README.md#local-verification-record-2026-12-29)). | Verified locally (2026-12-29; recorded in [README](../README.md#local-verification-record-2026-12-29)) | Engineering | Re-verify on target deployment; before any non-local use. |
| T12 | PostgreSQL schema/migrations and transactional idempotency under concurrent duplicate `event_id` (including payload-digest conflict handling, append-only trigger, composite cycle FK, timestamp CHECK constraints, source-submission uniqueness, ticket-list keyset pagination, and directory/QR read indexes). | Verified locally (2026-12-29; ticketing and directory addenda 2026-12-30; recorded in [README](../README.md#local-verification-record-2026-12-29)) | Engineering | Re-verify on target deployment; before any non-local use. |
| T13 | Redis rate-limit/event-cache fail-open behaviour (loss or unavailability never changes canonical state). | Verified locally (2026-12-29; recorded in [README](../README.md#local-verification-record-2026-12-29)) | Engineering | Re-verify on target deployment; before any non-local use. |
| T14 | MongoDB `ticket_events` projection upsert/idempotency, lag, per-row failure isolation, and rebuildability (never consulted for transitions/auth/idempotency). | Verified locally (2026-12-29; recorded in [README](../README.md#local-verification-record-2026-12-29)) | Engineering | Re-verify on target deployment; before any non-local use. |
| T15 | Docker Compose images/healthchecks/startup and API readiness (`/healthz`, `/readyz`) for the local stack. | Verified locally (2026-12-29; recorded in [README](../README.md#local-verification-record-2026-12-29)) | Engineering | Re-verify on target deployment; local run documentation is recorded in the README. |
| T16 | C++ ABI layout/parity with Rust and exhaustive transition matrix tests (native and Rust parity tests). | Verified locally (2026-12-29; recorded in [README](../README.md#local-verification-record-2026-12-29)) | Engineering | Re-verify on target deployment; before any non-local use. |
| T17 | Deferred: Baserow read-only projections, frozen direct edits to engine-managed fields, one-time import/reconcile, and n8n → Rust API ingress (not yet built). | To verify | Engineering | Pilot integration and cutover. |

## Open architecture decisions

- Which interface captures each production lifecycle action, and how actor identity/role is authenticated in production (T3; identity/auth is unresolved in ADR 0002). The local slice has an interim prototype bearer-token/membership model, not production auth.
- How ODK submissions and lifecycle actions reach n8n and the Rust API, and how delivery failure is detected (T1, T2, T6).
- Baserow read-only projection, direct-edit freeze, import/reconcile, and cutover from existing Baserow ticket/asset data; consistency of Baserow non-engine tables (T4, T8, T17).
- WhatsApp template/opt-in and India pricing confirmation (T7).
- Hosting provider, backup schedule/RPO/RTO, retention durations, DPA, and legal review (T9).
- Engine validation items T11–T16 and the T3 local prototype auth subset are Verified locally for the synthetic-data prototype (2026-12-29, plus the 2026-12-30 ticketing read/integrity and directory read/QR addenda; see the [Local verification record](../README.md#local-verification-record-2026-12-29)); re-verification on the target deployment remains required before any non-local or pilot use. T3 production identity/auth and interfaces, T17, and pilot integration items T1–T10 remain open.
- These must be resolved or explicitly accepted as pilot risks before go-live; none is assumed solved.
