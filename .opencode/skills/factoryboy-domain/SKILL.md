---
name: factoryboy-domain
description: Use when writing or reviewing FactoryBoy docs, ticket states, roles, evidence rules, metrics, or pilot scope for the Indian SMB factory maintenance registry.
---

# FactoryBoy Domain

Use this skill when writing or reviewing FactoryBoy documentation, ticket workflow states, roles, evidence rules, metrics, or pilot scope for the Indian SMB factory maintenance registry.

The canonical definitions live in [docs/mvp-scope.md](../../../docs/mvp-scope.md) and the [README glossary](../../../README.md#glossary). Link to them instead of forking definitions. Read [AGENTS.md](../../../AGENTS.md) first.

## Status and pilot cut

- FactoryBoy is a proposed Factory Maintenance Registry for Indian SMB factories. The pilot product, deployment, pilot customers, and integrations are not built or validated. A local synthetic-data engine vertical slice (C++ transition module, Rust API, PostgreSQL/Redis/MongoDB, Compose, e2e) is implemented and verified locally (2026-12-29; see the [Local verification record](../../../README.md#local-verification-record-2026-12-29)); it is not a pilot system and has no production authentication.
- The 14-day pilot cut targets ₹30,000 contracted MRR within 14 days with the first month collected by Day 14. The working hypothesis is 3 factories × ₹10,000/month (an alternative mix such as 6 × ₹5,000/month is allowed). Pricing and demand are **unvalidated hypotheses**, not results.
- AI triage is **default-off and deferred** for the two-week pilot and is not in the launch path.
- The pilot is one narrow workflow for one factory/site: 10–25 critical assets, one offline QR breakdown form, ticket workflow, one escalation rule, one PM checklist/register, and a short owner summary.

## Glossary (short form)

- **Factory / Site** — one plant or site belonging to a tenant. Tenant-owned rows carry `tenant_id` and `factory_id`; isolation is required between tenants and between factories of one tenant.
- **Asset** — a critical machine, line, or maintainable item in the pilot's 10–25 asset list. Each asset has a stable unique `asset_id` mapped one-to-one to a QR label and never reused for another asset.
- **Ticket** — the durable record of one reported breakdown problem for an asset. It has a stable `ticket_id` that survives all cycles and reopens.
- **Cycle** — one attempt to acknowledge and resolve a ticket, numbered from 1 as `cycle_no`. Every cycle needs fresh acknowledgement before it can be resolved.
- **Event** — an immutable, uniquely identified fact about a ticket or notification, carrying a durable `event_id`, used for idempotent processing and audit.
- **Report** — the short owner summary (proposed; not built) assembled from Baserow views/exports and engine read models: open tickets, ageing, repeat breakdowns, PM overdue/completion, and notification delivery failures.
- **PM** — preventive maintenance: the pilot asset list plus a checklist/register of due, overdue, and completed items. No automatic recurrence engine.

## Proposed roles (enforced as caller claims in the local slice only)

| Role | Pilot workflow permissions (proposed) |
| --- | --- |
| Operator / reporter | Create tickets via ODK submission; verify resolution; report Still Down. |
| Maintenance supervisor / technician | Acknowledge tickets; mark them Resolved. |
| Owner / manager | Verify resolution; reopen after failed verification or recurrence; view reports. |
| FactoryBoy onboarding lead (internal) | Configure the factory and support the pilot; no silent ticket edits. |

The local engine slice enforces this transition/role matrix for caller-claimed `actor_role` values; there is no production authentication, identity mapping, or ODK/Baserow action interface. Role mapping, separation of duties, self-verification rules, and whether one person holds several roles are confirmed at onboarding.

## Ticket state machine

`New → Acknowledged → Resolved → Verified`, with `Reopened` on Still Down or Reopen. See [Events and allowed transitions](../../../docs/mvp-scope.md#events-and-allowed-transitions) in [docs/mvp-scope.md](../../../docs/mvp-scope.md).

| From | Event | Authorized role (proposed) | To | Cycle effect |
| --- | --- | --- | --- | --- |
| — | Create ticket (ODK submission) | Operator / reporter | `New` | Starts cycle 1 at creation. |
| `New` | Acknowledge | Supervisor / technician | `Acknowledged` | None; records `acknowledged_at`. |
| `Reopened` | Acknowledge | Supervisor / technician | `Acknowledged` | None; records `acknowledged_at` for the new cycle. |
| `Acknowledged` | Resolve | Supervisor / technician | `Resolved` | None; records `resolved_at`. |
| `Resolved` | Verify | Operator / reporter **or** owner / manager | `Verified` | Ends the current cycle as verified; ticket has no open cycle. |
| `Resolved` | Still Down | Operator / reporter | `Reopened` | Ends the current cycle as not fixed; starts cycle n+1, reason `still_down`. |
| `Resolved` | Reopen (failed verification) | Owner / manager | `Reopened` | Ends the current cycle as not verified; starts cycle n+1, reason `failed_verification`. |
| `Verified` | Reopen (recurrence) | Owner / manager | `Reopened` | Prior cycle stays verified as history; starts cycle n+1, reason `recurrence`. |

Rules to keep straight:

- Only entry to `Reopened` increments the cycle number, by exactly one. `Reopened` requires a fresh Acknowledge and cannot jump to `Resolved`.
- **Still Down** is the operator/reporter action from `Resolved` when the fix did not work. It and **Reopen** both land in the same status (`Reopened`) on the same ticket but are different events with different reasons and roles. **Reopened** is the status; it applies after failed verification or recurrence as well as after Still Down.
- Recurrence from `Verified` starts a new cycle on the same ticket and leaves the prior cycle verified as history. Never create a duplicate ticket for a recurrence or Still Down.
- Invalid transitions (`New → Resolved`, `Acknowledged → Verified`, verification from `Reopened`, reuse of an old acknowledgement) are rejected without changing ticket state. Cycles are never deleted.
- `Verified` is the normal successful end state of a cycle. **`Closed` is only a reporting label** for a ticket whose current cycle is `Verified` and which has no open cycle. `Closed` is never written as a status and is never an event.

## Evidence rules

- ODK Central is the raw evidence store: original submissions, photos, form version, timestamps, and submitter/device identifiers as available. It is not automatically immutable, so access and edit rights must be restricted and audited.
- No silent edits or deletions. A correction is a new ODK submission that references the original `instanceID`/submission, states the reason and corrected values, and records submitter and time. The original stays stored and both are linked.
- PostgreSQL via the Rust API owns current engine state and source references (`source_submission_id` / source form version), not a replacement for raw evidence. Baserow holds non-engine configuration and read-only engine projections later (not built). Workflow-affecting corrections are new linked events with new `event_id`s.
- An ODK `instanceID` identifies only one raw submission. It may seed the creation event ID, but later actions (acknowledge, resolve, verify, Still Down, reopen) need their own durable unique event IDs.
- State-affecting actions go through the event ledger with actor, timestamp, type, ticket/cycle, and outcome. Direct edits to status/cycle fields are not an approved operating path.

## Metric definitions

Define metrics as in [Report metric definitions](../../../docs/mvp-scope.md#report-metric-definitions); all timestamps are stored with timezone (UTC recommended) and displayed in the factory timezone.

- **Acknowledgement time:** `acknowledged_at − opened_at` for acknowledged cycles. Report count, median, and unacknowledged count; never average missing cycles as zero.
- **Resolution time:** `resolved_at − opened_at` for resolved or later cycles. Report count and median; awaiting-resolution cycles are excluded and shown as open.
- **Open age:** `as_of_time − opened_at` for a current cycle not yet `Verified`. `Resolved` awaiting verification and `Reopened` awaiting acknowledgement both count as open. A reopened cycle's age restarts at its new `opened_at`; total ticket age may also be shown.
- **Repeat breakdowns:** for each asset, any breakdown cycle whose `opened_at` is after that asset's first breakdown cycle in the configured lookback window. Includes new tickets for the same asset and Still Down/Reopen cycles on an existing ticket; a ticket's own cycle 2+ is one case, not the whole definition. Report count and affected tickets/assets; see the canonical definition in [Report metric definitions](../../../docs/mvp-scope.md#report-metric-definitions).
- **PM overdue:** incomplete PM items whose due date is before today in the factory timezone, plus days overdue for the oldest item. PM completion is completed items divided by items due in the period, with on-time completion shown separately.
- **Downtime / availability:** not reported. The pilot does not capture production stop/start timestamps, so no downtime or availability figure may be claimed unless stop/start capture is added by an explicit scope decision.

## Privacy and scope guardrails

- Minimum data only. Photos and free text can contain people, whiteboards, or customer information; train users to avoid unnecessary personal data.
- Never put secrets, credentials, tokens, phone numbers, customer names, filled onboarding checklists, or personal absolute paths in the repository or `opencode.json`. Use placeholders.
- Consent/notice, retention, access control, India-region hosting, and DPAs are required before real customer data; these docs are not legal advice.
- Out of scope for the pilot: sensors, PLCs, SCADA, IoT, predictive maintenance; ERP, inventory, spares, purchasing, or finance; CCTV or photo/video analytics; full PM recurrence or automated work orders; AI autopilot or AI in the critical path; inbound WhatsApp ticket actions; custom per-client workflows, reports, servers, or hardware; multi-country deployments or runtime translation.
- Scope changes require an explicit decision and updated [docs/mvp-scope.md](../../../docs/mvp-scope.md) before work. Do not silently expand scope.

## India-first configuration

In the proposed pilot, non-engine per-factory settings live in Baserow configuration (not built yet), not code or environment variables: timezone; language (one configured language per factory in the pilot); shifts/business hours and holidays; categories; criticality; escalation threshold and contacts; notification settings and opt-in; currency (INR default, stored on records; the local slice's factory record stores `timezone`, `language`, and `currency` with INR default); repeat-breakdown lookback; PM settings. The model should accept other Asian locales/timezones/currencies by configuration later, without code changes. Use INR (₹), ISO dates, and the glossary.

## Checklist

- [ ] Terms, statuses, events, roles, and cycle numbering match [docs/mvp-scope.md](../../../docs/mvp-scope.md) and [README.md](../../../README.md#glossary).
- [ ] Claims use the canonical knowledge labels: **Verified** only with an as-of date and a recorded, traceable source; **Verified locally** only for the recorded local synthetic-data prototype run; un-cited desk research is **Prior research (source to record)**; the other labels are **To verify**, **Proposed**, **Draft**, and **Hypothesis**. No pilot product behaviour is claimed as implemented; only the local engine slice is recorded as implemented and verified locally.
- [ ] `Closed` appears only as a reporting label; `Verified` is the end state.
- [ ] No new status, event, metric, role, integration, or scope item without a decision recorded in the docs.
- [ ] No secrets or customer data; relative links resolve; `python tools/check_repo.py` passes.
