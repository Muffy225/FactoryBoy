# ADR 0001: Proposed Pilot Stack and Ownership Boundary

- **Status:** Proposed — **partially superseded** by [ADR 0002](0002-engine-service.md) (Proposed, 2026-12-29) for ownership of engine-managed state/assets/event ledger/outbox and transition enforcement. The original text below is retained as history; ODK Central, Baserow, n8n, and WhatsApp remain in scope.
- **Date:** 2026-12-29
- **Deciders:** FactoryBoy founder/product owner (to confirm)
- **Related:** [Architecture](../architecture.md), [MVP scope](../mvp-scope.md), [Pilot offer](../pilot-offer.md), [ADR 0002](0002-engine-service.md)

## Context

FactoryBoy is targeting a two-week paid pilot for Indian SMB factories: reach **₹30,000 contracted MRR within 14 days**, with the first month collected by Day 14. The hypothesis is 3 factories × ₹10,000/month (or an alternative mix such as 6 × ₹5,000/month). Pricing, demand, and conversion are unvalidated. The “under ₹10,000 budget” is ambiguous; working assumption: a one-time launch cash cap excluding founder time, with monthly costs still to be confirmed.

The pilot needs one narrow workflow: offline QR breakdown capture with a photo, ticket routing and escalation, a basic PM register, and a short owner summary. It must work for Indian factories first while keeping per-factory configuration ready for other Asian markets without code changes. No customer data, deployment, or integration has been validated yet.

## Decision (proposed)

Use a composed stack rather than a custom application for the pilot:

| Component | Proposed responsibility | Licence fact (prior research, as of 2026-12-29) |
| --- | --- | --- |
| **ODK Collect / ODK Central** | Offline form capture on factory devices; Central stores raw submissions and evidence. Raw evidence is **not automatically immutable**; corrections are new linked submissions, not silent edits. | ODK Central is Apache-2.0 and supports OData — **Prior research (2026-12-29); source to record**. |
| **Baserow** | System of record for assets, current ticket state, cycles, PM register, tenant/factory configuration, event ledger, notification outbox, and report source views. **Partially superseded by ADR 0002:** PostgreSQL via the Rust API owns engine-managed assets/ticket/cycle state and the event ledger; Baserow keeps operational UI, non-engine registers/config, and read-only projections later. | Baserow core is MIT — **Prior research (2026-12-29); source to record**. |
| **n8n** | Stateless orchestration only: validates and applies events, enforces transitions, updates the ledger, and dispatches outbox notifications. Workflow execution history is not system state. **Superseded by ADR 0002:** the C++ module enforces transition rules and the Rust API owns event application and the ledger; n8n remains stateless orchestration calling the Rust API. | n8n is fair-code under the Sustainable Use License, **not OSI open source** — **Prior research (2026-12-29); source to record**. |
| **WhatsApp Cloud API** | Outbound notifications only; no inbound ticket actions in the pilot. | Service-message pricing changed 1 Oct 2026: free up to 1,000 service messages per business number per month; templates are charged — **Prior research (2026-12-29); source to record**. Confirm India rates and approval requirements with the provider — **To verify**. |
| **Ollama (optional, later)** | Optional local AI triage; advisory only, **default off and deferred for the pilot**. | Ollama is MIT with a local REST API — **Prior research (2026-12-29); source to record**. |

**Source note:** The licence and pricing statements above are un-cited desk research as of 2026-12-29, not tests of the selected versions. Record primary sources and recheck the selected versions before any external or commercial reliance; a claim is not **Verified** until its source is recorded.

**Ownership rule:** ODK Central owns raw evidence; Baserow owns current workflow state and configuration; n8n owns no durable state. Every state-affecting request carries a durable unique `event_id` and is deduplicated through an event ledger in Baserow. An ODK `instanceID` identifies one raw submission only; later actions (acknowledgement, resolution, verification, Still Down, Reopen) require new unique event IDs. “Stateless” orchestration still requires durable deduplication. **Superseded in part by ADR 0002:** PostgreSQL via the Rust API owns engine-managed ticket/cycle state, assets, and the append-only event ledger; the C++ module enforces transition rules; Baserow retains operational UI and non-engine configuration, and n8n remains stateless orchestration.

**Deployment shape (proposed):** India-region Docker VPS hosting the self-hosted components, remote onboarding, QR labels printed/couried, and no per-client server or hardware. Hosting region, data-processing agreements, and DPDP Rules 2025 obligations must be reviewed; this ADR is not legal advice.

## Alternatives considered

| Alternative | Why not chosen for the 14-day pilot | Trade-off |
| --- | --- | --- |
| **Custom application** | Building offline forms, media capture, auth, notifications, and admin from scratch is too slow for a two-week paid pilot. | Maximum control and potentially simpler long-term product, but highest build and maintenance cost now. |
| **Off-the-shelf CMMS** | Could cover PM and tickets faster, but fit for offline QR capture, WhatsApp workflows, Indian SMB pricing, data ownership, and per-factory configuration is unverified. | Less integration work if a suitable vendor exists; requires vendor evaluation, pricing, and lock-in review. |
| **WhatsApp-only workflow** | Familiar to users, but weak as a structured system of record for ticket state, PM history, audit, repeat breakdowns, and owner reporting. | Lowest adoption friction; high manual effort and poor reporting/audit. |

## Consequences

- **Positive:** Uses existing offline capture, workflow, database, and messaging capabilities; keeps a clean evidence/state boundary; can be validated with a narrow pilot; supports no per-client infrastructure.
- **Licensing:** n8n’s fair-code Sustainable Use License is not OSI open source and may constrain redistribution or hosted resale; obtain legal review before commercial reliance. Baserow core is MIT, but edition/add-on licensing must be confirmed. ODK Central is Apache-2.0. Licence obligations are not legal advice.
- **Operations:** More moving parts (Central, Baserow, n8n, optional Ollama, VPS, backups, credentials, upgrades) than a single SaaS tool. A draft [runbook](../runbook.md) is required before go-live.
- **Lock-in and exit:** Baserow schema/views and ODK submissions must be exportable; design exports before onboarding and verify restore. Raw ODK evidence links and Baserow state should remain understandable without n8n.
- **Verification debt:** Actual authentication, API behaviour, rate limits, dedupe/upsert semantics, webhook/trigger behaviour, notification templates, and AI performance are unverified. Track them in the [integration verification register](../architecture.md#integration-verification-register).
- **Commercial:** Under the assumed one-time budget, recurring VPS, messaging, template, label, and courier costs may fall outside the cap. Confirm the budget interpretation before spending; no vendor prices are assumed here.
- **AI:** Default-off and out of the pilot critical path, so no AI accuracy, privacy, or hardware claims are made now.

## Open validation items

| Item | Status | Needed before |
| --- | --- | --- |
| ODK Central auth/API behaviour, limits, and backup/restore; target Collect version supports required QR prefill and offline photo flow | To verify | Pilot form build and go-live |
| Baserow auth/API behaviour, limits, atomic dedupe/unique enforcement, upsert behaviour, and tenant isolation model | To verify | Event-processing build and go-live |
| n8n auth/API behaviour, licence obligations for the intended use, trigger/retry semantics, and failure handling | To verify | Workflow build and go-live |
| WhatsApp Cloud API template approval, opt-in rules, India pricing/rates, and service-message limits | To verify | Customer messaging and cost sign-off |
| India-region VPS cost, capacity, backup, monitoring, and DPDP/DPA requirements | To verify | Any real customer data |
| Ollama hardware/model choice, latency, privacy, and switch controls | To verify | Any AI enablement (not in pilot) |

Decision is not accepted and no component is deployed until these are validated and recorded.
