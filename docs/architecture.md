# Architecture — Proposed Pilot System

- **Status:** Proposed; pre-implementation. No component is deployed or validated.
- **Scope:** Supports the pilot in [mvp-scope.md](mvp-scope.md). Commercial assumptions are in [pilot-offer.md](pilot-offer.md).
- **ADR:** [0001-stack.md](decisions/0001-stack.md) (Proposed, 2026-12-29). Terms follow the [glossary](../README.md#glossary).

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
Authorized lifecycle actions              n8n  <---- outbox dispatch loop
(ack, resolve, verify, reopen,       (stateless orchestration;
 still down; interface To verify)      no durable state)
        |                                     |        |
        +---------- unique events ------------+        +--> WhatsApp Cloud API
                                              |              (outbound only)
                                              v                    |
                                         Baserow  <----------------+ delivery/failure updates
                         (system of record: assets, ticket state/cycles,
                          PM register, tenant/factory config, event ledger,
                          notification outbox, report views)
                                              ^
                                              | read-only reports/exports
                                        Owner/manager

Optional later: local Ollama AI triage (advisory only, default OFF, deferred for pilot)
```

The diagram is a design proposal, not a claim about a specific integration mechanism. How submissions and actions reach n8n, how Baserow enforces deduplication, and which user interfaces capture lifecycle actions are **To verify** (see [verification register](#integration-verification-register)).

## Source-of-truth matrix

| Data or concern | Authoritative owner | Other components | Rule |
| --- | --- | --- | --- |
| Raw submissions, photos, original form data, correction submissions | **ODK Central** | Baserow stores references (`source_submission_id` / `instanceID`); n8n passes references only | Raw evidence is not automatically immutable. Never silently edit/delete; corrections are new linked submissions. |
| Current ticket/cycle state, status, timestamps, cycle number | **Baserow** | n8n computes and writes only through the event contract; reports read Baserow | No direct manual edits to status/cycle fields; validated events only. |
| Assets, PM checklist/register, tenant/factory configuration, users/roles, escalation settings | **Baserow** | n8n reads configuration per event; ODK form options may be generated from it, but Baserow remains authoritative | Configuration changes are recorded with actor and time (mechanism To verify). |
| Processed event IDs, outcomes, and transition audit trail | **Baserow event ledger** | n8n has no durable state; execution logs are not relied on as state | Every unique event has one ledger record; duplicate deliveries are no-ops. |
| Pending notifications, retry state, dispatch errors | **Baserow notification outbox** | n8n dispatches; WhatsApp Cloud API accepts/sends messages | A ticket transition never rolls back because a notification fails. `Sent` means provider accepted the request, not proof of reading/delivery. |
| Notification delivery/read receipts | **To verify** (provider-side status) | Baserow outbox may store receipt fields if available | Do not claim guaranteed delivery; use manual fallback on failure. |
| Orchestration definitions (n8n workflows) | **n8n** (future export/versioning location to establish) | No business state; configured to call the authorized event and dispatch paths | Workflow retries must be safe because all effects are idempotent. |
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

Exact ID formats and generation locations are implementation decisions **To verify**; they must guarantee uniqueness and survive replay. Create, replays of the same action, and distinct later actions must be distinguishable.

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

1. **Validate** schema, tenant/factory, actor identity, and authorized role using configuration in Baserow.
2. **Claim/dedupe by `event_id` before side effects.** If the event ID already exists in the ledger, return the recorded outcome without changing ticket state or creating notifications. If the same `event_id` arrives with a different payload, record/flag a conflict and change nothing.
3. **Check transition:** current status, expected cycle, and role must permit the event. Invalid transitions are rejected without state mutation.
4. **Apply atomically or recoverably:** ticket/cycle changes, the ledger record, and any outbox rows must be consistent. A replay of the same event ID after a partial failure must complete or return the prior result without duplicating state, cycles, ledger rows, or notifications.
5. **Enqueue, don't send inline:** state transitions create outbox rows keyed uniquely by `(event_id, purpose, recipient)` (or an equivalent enforced dedupe key). Notification dispatch is a separate idempotent step.
6. **Ledger is append-only:** store `event_id`, scope IDs, event type, ticket/cycle reference, actor and role, source submission reference, timestamps, payload digest, outcome (`applied` or `rejected`), rejection reason, result summary, linked outbox IDs, and schema version. Applied records are never edited; corrections add new events/submissions.

**Critical To-verify dependency:** Baserow must provide an enforceable uniqueness/atomicity mechanism for `event_id` (and outbox dedupe keys), and a consistent or recoverable write pattern across tables. If it cannot, the design needs an approved alternative before build. Optimistic checks on `status`/`cycle_no` alone do not prevent concurrent duplicate processing.

## Notification outbox, retry, and failure

- **Purposes in pilot:** new/reopened ticket notification to the maintenance supervisor (or configured recipient); escalation notification to the configured escalation contact. Additional notification types need explicit scope approval.
- **Flow:** ledgered event → outbox row(s) → outbox dispatcher in n8n → WhatsApp Cloud API → delivery state recorded. The ticket transition never waits on WhatsApp and is never rolled back by a messaging failure.
- **Outbox states (proposed):** `Pending` → `Claimed` → `Sent`; retryable failures move to `RetryScheduled` (or back to `Pending`) with `attempt_count`, `next_attempt_at`, and sanitized `last_error`; exhausted or non-retryable failures become `FailedPermanent`; missing/invalid opt-in becomes `Blocked` and triggers manual fallback. Exact retry counts and backoff are configured and tested during setup.
- **Idempotency:** at most one active outbox row per event/purpose/recipient via a unique dedupe key. A replay or reconciliation scan must not create a second row. If a provider call times out after the provider may have accepted it, duplicate messages are possible unless the provider supports idempotency; this limitation is **To verify** and must be handled in the manual procedure.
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
- **Isolation approach To verify:** confirm how Baserow (workspace/database/table permissions or row filters), ODK Central (projects/forms/app users), n8n (workflow/credential scoping), and hosting access separate tenants. A cross-tenant denial test is a go-live gate; row filters alone are not assumed sufficient.
- No shared WhatsApp sender or phone-number list may leak across factories without explicit configuration. Separate pilot instances/tenants must not be able to read each other’s evidence, outbox, or reports.
- **Per-factory configuration in Baserow:** timezone; language (one configured language in the pilot); shifts/business hours and holidays; asset categories; criticality levels; SLA/escalation threshold and contacts; notification settings, recipients and opt-in status; currency (INR default, stored with records); repeat-breakdown lookback; PM checklist/register settings.
- The configuration model is India-first and Asia-ready: adding a new Asian locale/timezone/currency/business calendar should be configuration, not a code change. The pilot does not claim multi-country or multi-language delivery; those remain deferred.

## Security, privacy, and retention

- **India-first hosting:** production data is intended for an India-region deployment. Actual VPS/provider, subprocessors, and any cross-border data flow are **To verify** before real customer data.
- **DPDP Rules 2025 (phased):** consent/notice, purpose limitation, retention, access control, and data-processing agreements are addressed now; this document is not legal advice and makes no compliance claim. Counsel review is required before onboarding a paying customer or collecting personal data.
- **Minimum data:** collect only what the workflow needs. Photos and free-text can contain people, whiteboards, or customer information; train users to avoid unnecessary personal data. Phone numbers and user records are access-controlled.
- **Access:** least-privilege per role; unique named accounts where supported; MFA, encryption in transit/at rest, log redaction, and session controls are **To verify** against selected versions. Shared credentials are prohibited.
- **Secrets:** stored in an approved secret manager/environment outside Git, scoped per component, rotated per [runbook](runbook.md). Never placed in docs, templates, form fields, workflow notes, or error messages.
- **Retention:** a documented per-customer schedule and DPA are agreed before go-live, covering ODK evidence, Baserow records, logs, backups, and exports. At pilot exit, return/export and delete customer data within the agreed period, including backups where feasible; legal hold exceptions are documented. Default durations are **To verify** with counsel/customer.
- **Incident handling:** use placeholder contacts in the runbook; preserve evidence, revoke exposed credentials, notify per agreement/legal requirements, and record lessons. Do not publish customer details.

## Deployment topology

- **Proposed:** an India-region Docker VPS hosts self-hosted ODK Central, Baserow, and n8n with their required data stores and media storage. Optional Ollama is **off** and not deployed for the pilot. WhatsApp Cloud API is an external provider.
- **Not proposed:** per-client servers, on-premise factory hardware, PLC/sensor gateways, or custom client software. Factory users run ODK Collect (and receive WhatsApp) on phones/tablets available at the plant; device ownership and minimum OS/browser support are **To verify**.
- **Onboarding is remote:** configure the factory, print and courier QR labels, guide on-site label placement, remote training, and remote UAT. Label specification/durability and courier lead time are confirmed at onboarding.
- Public endpoints, TLS, DNS, reverse proxy, firewall, SMTP/email, and exact container images/versions are implementation details **To verify**; no URLs, endpoints, or commands are assumed here. A UAT/test configuration separate from production data is required.

## Backup, restore, and export

- **Back up:** Baserow database (including event ledger, outbox, ticket/cycle data, config), ODK Central database and uploaded media/attachments/forms, n8n workflow definitions, and required non-secret configuration. Secrets are recovered via the approved secret store, not plain backups.
- **Controls (To verify and schedule before go-live):** encrypted backups in an India-region location, restricted access, automated success/failure monitoring included in daily checks, defined retention, and agreed RPO/RTO. No default schedule or duration is assumed.
- **Restore:** test a full restore into an isolated environment before the first go-live and after material changes. Verify tickets, cycles, ledger IDs, evidence links/media, outbox state, configuration, and reports. Record date, scope, result, and gaps.
- **Export/exit:** before or at pilot exit, provide ODK submissions and media with correction links, Baserow tables/views (CSV/JSON or equivalent verified export), configuration, and ledger. Verify export completeness and readability without n8n; return/delete per the agreed retention schedule. Export methods are **To verify**.

## Integration verification register

`Verified` is reserved for claims with a recorded primary source (none yet). V1–V6 are prior research as of **2026-12-29**, not tests of the selected versions, and need a source recorded before external reliance. Recheck selected versions before reliance. Owners are roles/placeholders to assign.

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
| T3 | Lifecycle action interface and actor/role authentication for acknowledge, resolve, verify, reopen, and still-down actions (candidate approaches: ODK follow-up forms or Baserow forms/views; neither validated). | To verify | Product / engineering | Before workflow build and UAT. |
| T4 | Baserow auth/API behaviour, limits, atomic unique `event_id` enforcement, concurrency/dedupe, upsert semantics, tenant isolation, and export/restore. | To verify | Engineering | Before event-processor build; before go-live. |
| T5 | n8n auth/API behaviour, trigger/retry/error-execution semantics, execution-log PII handling, workflow export, and credential scoping. | To verify | Engineering | Before workflow build; before go-live. |
| T6 | Event ingress from ODK/lifecycle interfaces into n8n, delivery guarantees, and duplicate/retry behaviour. | To verify | Engineering | Before build. |
| T7 | WhatsApp Cloud API template approval, opt-in capture, India pricing/rates, messaging limits, delivery receipts, and ambiguous-timeout behaviour. | To verify | Founder / engineering | Before messaging setup and cost sign-off. |
| T8 | Consistent or recoverable writes across Baserow tables if multi-table transactions are unavailable. | To verify | Engineering | Before go-live. |
| T9 | India-region VPS availability, costs, capacity, backup location, and DPDP/DPA/consent/retention review. | To verify | Founder / legal | Before any customer data or payment. |
| T10 | Ollama hardware/model performance, latency, data handling, and off-switch. | To verify | Engineering | Before any AI enablement (not pilot). |

## Open architecture decisions

- Which interface captures each lifecycle action, and how actor identity/role is authenticated (T3).
- How ODK submissions and lifecycle actions reach n8n, and how delivery failure is detected (T1, T2, T6).
- Whether Baserow offers the required atomic dedupe/consistency; otherwise an approved alternative design (T4, T8).
- WhatsApp template/opt-in and India pricing confirmation (T7).
- Hosting provider, backup schedule/RPO/RTO, retention durations, DPA, and legal review (T9).
- These must be resolved or explicitly accepted as pilot risks before go-live; none is assumed solved.
