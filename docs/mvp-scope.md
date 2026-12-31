# MVP Scope — 14-Day Paid Pilot

- **Status:** Proposed pilot scope. The pilot workflow, integrations, and commercial parts are not implemented or pilot-tested; only the local synthetic-data engine vertical slice is implemented and verified locally (see the [Local verification record](../README.md#local-verification-record-2026-12-29)).
- **Commercial context:** Target ₹30,000 contracted MRR within 14 days; pricing and demand are unvalidated hypotheses. See [pilot-offer.md](pilot-offer.md).
- **Stack context:** [ADR 0001](decisions/0001-stack.md), [ADR 0002](decisions/0002-engine-service.md), and [architecture.md](architecture.md). Terms follow the [glossary](../README.md#glossary).

## Problem and personas

Indian SMB factories often record breakdowns on paper, phone calls, or WhatsApp. There is no reliable register of which critical asset failed, who responded, how long it stayed open, whether the fix was verified, or which preventive-maintenance (PM) items are overdue. The pilot tests whether one narrow QR-plus-ticket workflow can create that register in two weeks.

| Persona | Goal in the pilot | Proposed workflow role |
| --- | --- | --- |
| **Owner / plant manager** | See open breakdowns, ageing, repeat problems, and PM overdue without chasing people. | Verify resolved work, reopen when needed, receive escalations, view short summary/reports. |
| **Maintenance supervisor / technician** | Know what failed, where, and how urgently; record the fix. | Acknowledge tickets; mark them resolved. |
| **Operator / line reporter** | Report a breakdown quickly and confirm whether it was actually fixed. | Create tickets; verify resolution; report Still Down. |
| **FactoryBoy onboarding lead (internal)** | Configure one factory, train users, run UAT, and support the pilot. | Configuration and support only; no silent ticket edits. |

The workflow roles are **proposed**. Role-to-person mapping, separation of duties, and whether one person may hold multiple roles are confirmed during onboarding.

## End-to-end pilot journey

1. **Qualify and commit:** sponsor/champion identified, pilot scope agreed, onboarding checklist started, commercial terms signed, and first-month payment collected where applicable.
2. **Configure:** capture factory profile (timezone, language, shifts/business hours, holidays, categories, criticality, currency INR, escalation contact, notification recipients), 10–25 critical assets, users, and PM checklist.
3. **Label assets:** print QR labels for the agreed assets and courier them to the factory; place and test-scan them.
4. **Capture a breakdown offline:** an operator scans the asset QR label in ODK Collect, completes one breakdown form (asset confirmation, description/category, photo), and submits. Offline submissions sync when connectivity returns.
5. **Create ticket and notify:** the Rust API accepts the submission event, deduplicates it by event ID in PostgreSQL, creates cycle 1 of a ticket in `New`, records the event in the append-only PostgreSQL event ledger, and (later) enqueues an outbound WhatsApp notification to the maintenance supervisor through the outbox.
6. **Acknowledge and resolve:** the supervisor acknowledges (`Acknowledged`) and later resolves (`Resolved`), each as a uniquely identified event.
7. **Verify or challenge:** the operator/reporter verifies (`Verified`) or reports `Still Down`; the owner/manager may verify or reopen. Still Down, failed verification, or recurrence produces `Reopened` and starts a new cycle requiring fresh acknowledgement.
8. **Run PM basics:** the factory records PM checklist items with due dates, completion, and overdue visibility.
9. **Escalate and report:** one escalation rule runs for unacknowledged cycles; the owner receives a short summary covering open tickets, ageing, repeat breakdowns, and PM overdue. At Day 14, review gates, collect cash, and decide conversion or exit.

## Pilot cut: Must / Should / Won’t

### Must (pilot cannot be accepted without these)

- One narrow workflow for **one factory/site per pilot instance**, with tenant and factory isolation.
- **10–25 critical assets** with a unique asset ID, name/description, line/location, criticality, and QR label mapping.
- **One ODK breakdown form with a required or strongly expected photo**, usable offline; QR scan identifies/confirms the asset. Raw evidence stays in ODK Central.
- **Ticket state machine** in [Ticket workflow](#ticket-workflow-proposed): `New → Acknowledged → Resolved → Verified`, plus `Reopened` on Still Down/Reopen, with cycle numbering and proposed role permissions.
- **One escalation rule:** an unacknowledged ticket in `New` or `Reopened` past the factory-configured threshold during business hours notifies the configured escalation contact once per cycle. Threshold is set during onboarding.
- **Outbound WhatsApp notifications** for new/reopened tickets and escalations, via a durable outbox with retry/failure visibility. Inbound WhatsApp ticket actions are not included.
- **Basic PM register:** asset-linked checklist items with due date, completion status/date/by, and overdue views. No automatic recurrence engine.
- **Short owner summary:** open tickets, ageing, repeat breakdowns, PM overdue/completion, and delivery/escalation failures, at an agreed cadence and at Day 14; assembled from Baserow views/export and engine read models, not a custom report builder.
- **Evidence and audit rules:** ODK evidence is append-only in practice; corrections are new linked submissions, never silent edits. Workflow changes go through unique events and the ledger.
- **Idempotency and manual fallback:** duplicate submissions/events do not duplicate tickets, transitions, cycles, or notifications; fallback procedure exists and is rehearsed.
- **Tested backup/restore, access control, consent/retention/DPA steps, and UAT** before go-live.

### Should (include if it does not delay the gate)

- Simple CSV/export views for owner summary and exit; exportability checked during setup.
- Basic replacement process for damaged QR labels.
- Daily health check completed by the onboarding/support owner.
- Onboarding template completed and stored privately per pilot.

### Won’t (explicitly out of scope for the pilot)

- Sensors, PLCs, SCADA, IoT, or machine data; predictive maintenance.
- ERP, inventory, spare-parts, purchasing, or finance integration.
- CCTV or photo/video analytics.
- Full PM recurrence engine, automated work orders, or complex scheduling.
- AI autopilot, automatic triage actions, or AI in the critical path (optional local Ollama triage is default-off and deferred).
- Inbound WhatsApp ticket creation, acknowledgement, resolution, or verification in the pilot.
- Custom per-client workflow builds, bespoke reports, or per-client servers/hardware.
- Multi-country deployments or runtime multi-language translation; the configuration model supports per-factory language/timezone/currency, but the pilot delivers one configured language per factory.
- Inventory, bills of materials, contractor management, and advanced analytics.

## Ticket workflow (proposed)

### Statuses

| Status | Meaning | Editable directly? |
| --- | --- | --- |
| `New` | Cycle opened; no acknowledgement yet. | No — reached only by ticket creation; `Reopened` + Acknowledge goes to `Acknowledged`, not `New`. |
| `Acknowledged` | A supervisor/technician owns the current cycle. | No. |
| `Resolved` | Fix reported; awaiting verification. Ticket is still open. | No. |
| `Verified` | Normal successful end state of the current cycle. | No. |
| `Reopened` | A new cycle has started after `Still Down` or `Reopen`; fresh acknowledgement is required. | No. |
| **`Closed`** | **Reporting label only** for a ticket whose current cycle is `Verified` and which has no open cycle. | Not a status; never written as a status. |

### Events and allowed transitions

| From | Event | Authorized role (proposed) | To | Cycle effect |
| --- | --- | --- | --- | --- |
| — | Create ticket | Operator/reporter (via ODK submission) | `New` | Starts cycle 1 at creation time. |
| `New` | Acknowledge | Maintenance supervisor/technician | `Acknowledged` | None; records `acknowledged_at` for the current cycle. |
| `Reopened` | Acknowledge | Maintenance supervisor/technician | `Acknowledged` | None; records `acknowledged_at` for the new cycle. |
| `Acknowledged` | Resolve | Maintenance supervisor/technician | `Resolved` | None; records `resolved_at`. |
| `Resolved` | Verify | Operator/reporter **or** owner/manager | `Verified` | Ends current cycle as verified and records `verified_at`; ticket has no open cycle. |
| `Resolved` | Still Down | Operator/reporter | `Reopened` | Ends current cycle as not fixed; starts cycle `n+1`, sets `opened_at`, reason `still_down`. |
| `Resolved` | Reopen (failed verification) | Owner/manager | `Reopened` | Ends current cycle as not verified; starts cycle `n+1`, sets `opened_at`, reason `failed_verification`. |
| `Verified` | Reopen (recurrence) | Owner/manager | `Reopened` | Prior cycle stays verified as history; starts cycle `n+1`, sets `opened_at`, reason `recurrence`. |

**Rules**

- Cycle 1 opens when the ticket is created. Cycle number increments by exactly one on each entry to `Reopened`; no other event creates a cycle.
- `Reopened` cannot jump to `Acknowledged` by reuse of an old acknowledgement, and cannot jump directly to `Resolved`. Fresh `Acknowledge` is required for every cycle.
- No direct `New → Resolved`, no `Acknowledged → Verified`, no verification from `Reopened`, and no deletion of a cycle. Invalid transitions are rejected without changing ticket state.
- Only current-cycle fields are shown as the ticket status; prior cycles are retained as history. A ticket is “Closed” in reports only while its current cycle is `Verified`.
- `Still Down` and `Reopen` both result in the same status (`Reopened`) but are different events/reasons. Operator/reporter can trigger `Still Down`; owner/manager can trigger `Reopen` after failed verification or recurrence. Whether owner/manager may also use Still Down is an open question; default is the table above.
- Role permissions are proposed. The local engine slice enforces the transition role matrix for authenticated actors using per-factory role memberships (local prototype bearer tokens; T3 local subset, Verified locally). Production authentication, identity mapping, and ODK Central/Baserow action interfaces are not implemented; the engine's dedicated ODK submission-ingestion endpoint for n8n-forwarded references is implemented and verified locally. One person may hold multiple roles in a small factory, but self-verification and separation-of-duties rules are confirmed per pilot.

## Evidence and immutability rules

- **ODK Central is the raw evidence store:** original submissions, photos, form version, timestamps, submitter/device identifiers as available. It is **not automatically immutable**; access and edit rights must be restricted and audited.
- **No silent edits or deletions.** A correction is a new ODK submission that explicitly references the original submission/`instanceID`, states the reason and corrected values, and identifies the submitter and time. The original remains stored and both records are linked.
- **Canonical engine state and references:** PostgreSQL via the Rust API is the sole writer of tenant/factory/asset/QR mapping and current ticket/cycle state, cycle history, timestamps, and source references (`source_submission_id` / source form version). Baserow is the operational UI and owns non-engine registers/config (PM register, report definitions) plus read-only projections of engine-managed fields later. **Pilot amendments ([ADR 0003](decisions/0003-pilot-decisions.md), [ADR 0004](decisions/0004-pm-register-and-owner-summary.md)): notification recipients, the escalation threshold, business hours, holidays, the PM register, and the owner-summary cadence/delivery snapshots are engine-owned in PostgreSQL for the pilot**, managed through the engine API; Baserow may take over this configuration and the PM register after the pilot. Neither replaces the raw evidence store.
- **Append-only event history:** every state-affecting action gets a new durable unique `event_id` in the PostgreSQL append-only `event_ledger` (written by the Rust API in the same transaction as the state change) with actor, timestamp, event type, ticket/cycle, outcome, and payload digest; the C++ transition module validates transitions. Direct edits to status/cycle fields are not an approved operating path, and direct Baserow status/cycle edits are disabled.
- **Corrections affecting workflow** (for example, wrong asset or category) are handled as a new linked event with a new `event_id`; existing ledger rows and prior transitions are not overwritten. How the workflow side records a correction without an invalid transition is finalized in the architecture build.
- **One ODK `instanceID` is not a ticket or lifecycle ID.** It may seed the creation event ID, but every later action uses its own event ID. Ticket ID is stable across cycles.
- **Pilot build note:** the engine's `POST .../ingest/odk/submissions` endpoint derives the creation event ID as `odk:{submission_id}` and stores `source_submission_id`/`source_form_version` references only; raw evidence stays in ODK Central, and the n8n side resolves the effective asset code (scanned QR or manual list selection) through the directory API before calling it.

## PM minimum

- Asset list is the same 10–25 critical assets used for QR labels.
- The PM register holds one or more checklist items per asset: item description, due date, status (e.g., not done/done), completion date/by, and optional note. Evidence photos for PM are optional and not required for pilot acceptance.
- The factory sets due dates manually; the register shows due, overdue, and completed items. No automatic recurrence, generation of future occurrences, work-order dispatch, or compliance certification.
- A PM item is **overdue** when its due date is before today in the factory timezone and it is not complete.
- **Pilot build note ([ADR 0004](decisions/0004-pm-register-and-owner-summary.md)):** the engine-owned PM register (implemented and verified locally) stores these items with asset linkage and overdue evaluation in the factory timezone; the outbound owner-summary channel remains To verify.

## Report metric definitions

All timestamps are stored with timezone (UTC recommended in storage; displayed in factory timezone). Metrics are computed per cycle unless noted. The short owner summary uses these definitions and states the reporting window.

| Metric | Definition |
| --- | --- |
| **Acknowledgement time** | For an acknowledged cycle: `acknowledged_at − opened_at`, in elapsed time. Report count, median, and unacknowledged count; do not average across missing cycles as zero. |
| **Resolution time** | For a resolved or later cycle: `resolved_at − opened_at`, in elapsed time. Report count and median; cycles awaiting resolution are excluded and shown as open. |
| **Open age** | For a current cycle not yet `Verified`: `as_of_time − opened_at`. `Resolved` awaiting verification and `Reopened` awaiting acknowledgement both count as open. Reopened age starts at the new cycle’s `opened_at`, with total ticket age also available. |
| **Repeat breakdowns** | For each asset, any breakdown cycle whose `opened_at` is after that asset’s first breakdown cycle in the configured lookback window. This includes new tickets for the same asset and Still Down/Reopen cycles on an existing ticket; a ticket’s own cycle 2+ is one case, not the whole definition. Report the count and affected tickets/assets; the lookback window is agreed at onboarding. |
| **PM overdue** | Count of incomplete PM items whose due date is before today in the factory timezone, plus days overdue for the oldest item. |
| **PM completion** | Completed PM items divided by items due in the reporting period; show on-time completion separately (`completed_on ≤ due_date`). |
| **Downtime** | **Not reported.** The pilot does not capture production stop/start timestamps, so no downtime or availability figure is claimed. Adding stop/start capture is out of scope and would need a new definition. |

## Acceptance scenarios

These are required UAT scenarios; they are not results. Passing requires evidence retained in the pilot workspace.

| ID | Scenario | Steps | Expected result |
| --- | --- | --- | --- |
| **A1** | Happy path | Operator submits breakdown with photo offline; sync; supervisor acknowledges and resolves; operator or manager verifies. | One ticket, cycle 1, transitions `New → Acknowledged → Resolved → Verified`; each has one ledger row and timestamp; one creation notification (plus any configured escalation); reports show it as `Closed` while current cycle is `Verified`. |
| **A2** | Still Down after Resolved | After `Resolved`, operator reports `Still Down`; supervisor acknowledges and resolves again; operator verifies. | Cycle 1 ends unverified; cycle 2 starts as `Reopened` at the event time; fresh acknowledgement is required; cycle 2 ends `Verified`; ticket history shows both cycles and no duplicate ticket. |
| **A3** | Recurrence after Verified | After cycle 1 is `Verified`, owner/manager reopens the ticket for recurrence; supervisor acknowledges/resolves; verifier completes. | Prior cycle stays verified; cycle 2 starts as `Reopened`, appears open and as a repeat breakdown, requires fresh acknowledgement, then can reach `Verified`; reporting distinguishes open from closed correctly. |
| **A4** | Duplicate offline sync | The same ODK submission is synced or delivered more than once (including a retry); also replay one lifecycle event with the same event ID. | Exactly one ticket/transition/cycle increment and one ledger row per unique event ID; no duplicate outbound notification; duplicate attempts are acknowledged as no-ops; state matches the single-event result. |
| **A5** | Missed notification fallback | Creation or escalation notification fails or is not delivered (e.g., provider error, missing opt-in). | Ticket creation/transition is committed and not rolled back; outbox records the failure and retry state; manual fallback reaches the supervisor/escalation contact; response is recorded through an approved path; owner summary shows the delivery failure and recovery. |

## Success metrics and gates

**Non-negotiable integrity gates (must pass before go-live and at Day 14):**

- All five acceptance scenarios pass in UAT; no duplicate ticket, transition, cycle, or notification in tests.
- Tenant/factory isolation check passes; users see only their factory’s data and evidence.
- Backup and restore are tested; manual fallback is rehearsed; no secrets or customer data are committed.
- Raw-evidence corrections remain traceable; status/cycle fields cannot be silently overwritten in normal operation.

**Adoption metrics (proposed; targets confirmed with the sponsor at onboarding):**

- At least 80% of pilot breakdowns are captured as ODK/QR tickets rather than only in the manual fallback log.
- At least 80% of critical-asset PM items due during the pilot are recorded in the register.
- Acknowledgement and resolution time baselines/targets are agreed per factory; report actuals, not targets as results.
- Short owner summary is delivered at the agreed cadence and reviewed at Day 14.

**Commercial gates (unvalidated hypothesis):**

- ₹30,000 contracted MRR within 14 days, with first-month cash collected by Day 14; 3 × ₹10,000/month is the base hypothesis, 6 × ₹5,000/month is allowed.
- MRR, cash collected, and go-lives are reported separately. LOIs, free pilots, setup fees, and pipeline do not count as MRR.
- Early paid-commitment gate and feature freeze: see [pilot-offer.md](pilot-offer.md#14-day-plan-and-commercial-gate). If the gate is missed, effort shifts to sales qualification, not extra features.

## Assumptions and open questions

- **Pricing and conversion are hypotheses.** ₹10,000/month and the 14-day target are not validated.
- **Budget ambiguity:** assume “under ₹10,000” is a one-time launch cash cap excluding founder time; confirm whether monthly, what it covers, and who approves spend.
- **External integration facts** in ADR 0001 are prior research as of 2026-12-29; auth/API limits, QR prefill in the target Collect version, Baserow projection/API behaviour, n8n semantics, WhatsApp template approval/India rates, and Ollama performance are [To verify](architecture.md#integration-verification-register). Engine validation items T11–T16, T18–T23, and the T3 local prototype subset (including the 2026-12-31 production-mode gating, `/action` page contract, and reporter attribution per [ADR 0005](decisions/0005-lifecycle-action-and-reporter-attribution.md), Proposed) are **Verified locally** only (synthetic-data prototype; see the [Local verification record](../README.md#local-verification-record-2026-12-29)); T3 production identity/auth/TLS, browser/device UAT, T17, and all pilot integrations remain To verify.
- **Roles and staffing:** who verifies when the reporter is unavailable; whether self-verification is allowed; whether supervisor and technician are separate people.
- **Devices/connectivity:** who owns the devices used for ODK Collect, whether offline sync works at the plant, and who is trained to sync.
- **QR labels:** label material/placement, asset naming, printing/courier lead time, and replacement process.
- **Escalation numbers:** threshold and contact are set per factory at onboarding; no universal default is assumed.
- **Language:** one configured language per factory in the pilot; local-language usability and later Asia expansion need validation.
- **Legal/privacy:** DPDP Rules 2025 consent, retention, access control, and data-processing terms need review before real customer data; these docs are not legal advice.
- **Manual fallback and bases:** how a ticket or evidence is entered after a manual report, and whether a paper/WhatsApp log is accepted as raw evidence, are finalized during setup.
- **Commercial terms:** pilot agreement, DPA, refund/exit, and conversion terms need counsel review before collecting payment.
