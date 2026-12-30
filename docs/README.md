# Documentation Index

FactoryBoy is a proposed Factory Maintenance Registry for Indian SMB factories. These documents define a two-week paid pilot hypothesis; they do not describe a running pilot product. A local synthetic-data engine vertical slice is implemented and verified locally (see the [Local verification record](../README.md#local-verification-record-2026-12-29)). Start with the root [README](../README.md).

## Index

| Document | Purpose | Status |
| --- | --- | --- |
| [README.md](../README.md) | Product summary, ICP, status, commercial hypothesis, repo map, local run commands, verification record, conventions, and glossary. | Docs plus local synthetic-data engine vertical slice implemented and verified locally (including T3 local prototype auth, ticket-list/integrity hardening, directory read/QR APIs, the notification outbox foundation with asset QR replacement, the owner-summary metrics read, engine-owned notification/escalation configuration, the dispatch claim/outcome interface, the escalation scheduler, the engine-owned PM register, assembled owner-summary delivery snapshots, and the ODK submission ingestion endpoint); no pilot product; target not achieved |
| [mvp-scope.md](mvp-scope.md) | Pilot problem, personas, journey, Must/Should/Won’t, ticket state machine and roles, evidence rules, PM minimum, metrics, acceptance scenarios, gates, and open questions. | Proposed pilot scope |
| [architecture.md](architecture.md) | Proposed context, ownership matrix, Rust/C++ engine service and vertical slice, IDs/idempotency, auth, outbox, escalation, isolation, security, deployment, backup, config, and verification register. | Proposed for pilot; engine vertical slice, local prototype auth subset, ticket-list/integrity hardening, directory read/QR APIs, notification outbox foundation with asset QR replacement, owner-summary metrics read, engine-owned notification/escalation configuration, the dispatch claim/outcome interface, the escalation scheduler, the engine-owned PM register, assembled owner-summary delivery snapshots, and the ODK submission ingestion endpoint implemented and verified locally (production auth, n8n/WhatsApp dispatch, outbound owner-summary delivery, and pilot integration unvalidated) |
| [pilot-offer.md](pilot-offer.md) | ICP and disqualifiers, deliverables, pricing hypothesis, MRR math, 14-day plan and gate, prerequisites, conversion terms, budget caveat, and risks. | Unvalidated commercial hypothesis |
| [runbook.md](runbook.md) | Draft procedures for manual fallback, daily checks, replay, backup/restore, credential rotation, incidents, and AI off-switch. | Draft; local backup/restore drill verified locally (2026-12-30); finalize during pilot setup |
| [decisions/0001-stack.md](decisions/0001-stack.md) | ADR for the proposed stack, ownership boundary, alternatives, consequences, and validation items. | Proposed (2026-12-29); partially superseded by 0002 |
| [decisions/0002-engine-service.md](decisions/0002-engine-service.md) | ADR for the Rust API + C++ transition engine, PostgreSQL/Redis/MongoDB roles, ownership and no-dual-write rules, migration, and validation items. | Proposed (2026-12-29); local slice implemented and verified locally (2026-12-30 addenda: ticketing reads, directory reads/QR, notification outbox foundation, owner-summary metrics, notification/escalation configuration, dispatch claim/outcome, escalation scheduler, PM register/owner-summary delivery); partially amended for the pilot by 0003 and 0004 |
| [decisions/0003-pilot-decisions.md](decisions/0003-pilot-decisions.md) | ADR for the 2026-12-30 owner decisions: claim-endpoint dispatch interface, engine-owned notification/escalation configuration, engine-internal escalation scheduler, and hardened bearer-token pilot authentication. | Accepted for pilot (2026-12-30); configuration foundation, dispatch claim/outcome interface, and escalation scheduler implemented and verified locally; n8n/WhatsApp execution and auth hardening To verify |
| [decisions/0004-pm-register-and-owner-summary.md](decisions/0004-pm-register-and-owner-summary.md) | ADR for the 2026-12-30 pilot build decision: engine-owned PM register and owner-summary cadence/delivery snapshots for the pilot only; outbound delivery To verify. | Accepted for the pilot local build (2026-12-30); PM register, extended summary metrics, schedule config, and cadence worker implemented and verified locally; outbound delivery and post-pilot Baserow migration To verify |
| [pilot-onboarding.md](../templates/pilot-onboarding.md) | Fill-in onboarding and go-live checklist for one pilot factory. | Blank template; copy outside the repo before filling |

## Conventions and glossary

Documentation conventions and the canonical glossary live in the root README: [Documentation conventions](../README.md#documentation-conventions) and [Glossary](../README.md#glossary). Use those terms consistently; do not fork definitions into separate documents.

Status labels used here:

- **Verified (as of date)** — claim supported by a recorded, traceable primary source; record the source and recheck before reliance.
- **Verified locally (as of date)** — claim supported by a recorded local prototype run in the root README's [Local verification record](../README.md#local-verification-record-2026-12-29); local synthetic-data verification only, not pilot or independent validation.
- **Prior research (source to record)** — un-cited desk research with an as-of date; not yet Verified; record a primary source before external reliance.
- **To verify** — required before design, build, or go-live dependence.
- **Proposed** — design or decision awaiting validation or acceptance.
- **Draft** — procedure or scope to finalize during pilot setup.
- **Hypothesis** — commercial assumption, not a fact or result.
