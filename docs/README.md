# Documentation Index

FactoryBoy is a proposed Factory Maintenance Registry for Indian SMB factories. These documents define a two-week paid pilot hypothesis; they do not describe a running product. Start with the root [README](../README.md) and [AGENTS.md](../AGENTS.md).

## Index

| Document | Purpose | Status |
| --- | --- | --- |
| [README.md](../README.md) | Product summary, ICP, status, commercial hypothesis, repo map, check command, conventions, and glossary. | Barebones docs; target not achieved |
| [AGENTS.md](../AGENTS.md) | Read order, source-of-truth precedence, guardrails, conventions, and verification. | Working agreement |
| [mvp-scope.md](mvp-scope.md) | Pilot problem, personas, journey, Must/Should/Won’t, ticket state machine and roles, evidence rules, PM minimum, metrics, acceptance scenarios, gates, and open questions. | Proposed pilot scope |
| [architecture.md](architecture.md) | Proposed context, ownership matrix, IDs/idempotency, outbox, escalation, isolation, security, deployment, backup, config, and verification register. | Proposed; pre-implementation |
| [pilot-offer.md](pilot-offer.md) | ICP and disqualifiers, deliverables, pricing hypothesis, MRR math, 14-day plan and gate, prerequisites, conversion terms, budget caveat, and risks. | Unvalidated commercial hypothesis |
| [runbook.md](runbook.md) | Draft procedures for manual fallback, daily checks, replay, backup/restore, credential rotation, incidents, and AI off-switch. | Draft; finalize during pilot setup |
| [decisions/0001-stack.md](decisions/0001-stack.md) | ADR for the proposed stack, ownership boundary, alternatives, consequences, and validation items. | Proposed (2026-12-29) |
| [pilot-onboarding.md](../templates/pilot-onboarding.md) | Fill-in onboarding and go-live checklist for one pilot factory. | Blank template; copy outside the repo before filling |

## Conventions and glossary

Documentation conventions and the canonical glossary live in the root README: [Documentation conventions](../README.md#documentation-conventions) and [Glossary](../README.md#glossary). Use those terms consistently; do not fork definitions into separate documents.

Status labels used here:

- **Verified (as of date)** — claim supported by a recorded, traceable primary source; record the source and recheck before reliance.
- **Prior research (source to record)** — un-cited desk research with an as-of date; not yet Verified; record a primary source before external reliance.
- **To verify** — required before design, build, or go-live dependence.
- **Proposed** — design or decision awaiting validation or acceptance.
- **Draft** — procedure or scope to finalize during pilot setup.
- **Hypothesis** — commercial assumption, not a fact or result.
