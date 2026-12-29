# AGENTS.md — Working Agreement

This file governs how agents and contributors work in the FactoryBoy repository. FactoryBoy is a documentation-led project whose local synthetic-data engine vertical slice is implemented and verified locally (see the [Local verification record](README.md#local-verification-record-2026-12-29)); the pilot product, integrations, and commercial claims remain proposed, not built, deployed, or validated.

## Read order

1. This file.
2. [docs/README.md](docs/README.md) for the index and pointer to [README.md](README.md#glossary).
3. [docs/decisions/0001-stack.md](docs/decisions/0001-stack.md) and [docs/decisions/0002-engine-service.md](docs/decisions/0002-engine-service.md) (proposed ADRs; 0002 partially supersedes 0001).
4. [docs/architecture.md](docs/architecture.md).
5. [docs/mvp-scope.md](docs/mvp-scope.md).
6. Task-relevant material: [docs/pilot-offer.md](docs/pilot-offer.md), [docs/runbook.md](docs/runbook.md), [templates/pilot-onboarding.md](templates/pilot-onboarding.md), and tooling notes in [.opencode/README.md](.opencode/README.md) and [tools/README.md](tools/README.md).

## Source-of-truth precedence

When documents conflict, use this order and report the conflict rather than silently reinterpreting it:

1. **ADRs** in `docs/decisions/` for stack and architecture decisions (currently [0001](docs/decisions/0001-stack.md) and [0002](docs/decisions/0002-engine-service.md) are **Proposed**, so they record intent, not a validated implementation; 0002 partially supersedes 0001).
2. [docs/architecture.md](docs/architecture.md) for component responsibilities, ownership, security, and integration contracts.
3. [docs/mvp-scope.md](docs/mvp-scope.md) for pilot scope, workflow states, roles, evidence rules, PM minimum, and acceptance scenarios.
4. **Code and tests, when present**, for what is actually implemented and verified; if implementation and design differ, flag the drift and update docs or get a decision — do not assume the doc is current.
5. [docs/pilot-offer.md](docs/pilot-offer.md) for commercial hypotheses. Commercial statements remain unvalidated until customer and counsel confirmation; they do not override product scope.

Ticket wording, status names, cycle numbering, and event names must match the canonical definitions in [docs/mvp-scope.md](docs/mvp-scope.md). `Verified` is the normal successful end state; `Closed` is only a reporting label, never a status.

## Guardrails

- **No secrets or real customer data.** Never commit credentials, tokens, phone numbers, customer names, production exports, or filled-in onboarding checklists. Use placeholders and keep local configuration out of version control.
- **No invented facts or interfaces.** Do not invent install/start/deploy commands, API paths, auth headers, UI paths, vendor prices, limits, n8n node names, ODK widget/deep-link syntax, Baserow upsert semantics, or Ollama API details. Label **Verified (as of date)** only with a traceable source; otherwise write **To verify** and add it to the verification register in [docs/architecture.md](docs/architecture.md#integration-verification-register).
- **No silent scope expansion.** Check the Must/Should/Won’t lists in [docs/mvp-scope.md](docs/mvp-scope.md). Deferred items such as PLC/sensors, ERP, inventory, predictive maintenance, custom reports, inbound WhatsApp actions, and custom per-client workflows need an explicit decision and updated scope first.
- **Human confirmation for AI and status changes.** AI is default-off and deferred for the pilot. AI output may only advise; never auto-enable AI or automate ticket status transitions. Every transition requires the authorized human action defined in the proposed role model. The local engine slice enforces that role matrix for unverified caller-claimed roles; production authentication and role mapping are not implemented.
- **Verify before claiming done.** Inspect the final diff, check links and file boundaries, and run the repository check. Never claim a check ran or passed if it did not; report what was actually run and any gaps.
- **Stay inside the assigned scope.** Do not edit files outside the task’s stated boundaries, overwrite unrelated work, or run `git add`, `git commit`, `git push`, or history-changing commands unless explicitly instructed.

## Conventions

- Write in concise Markdown with relative links that resolve; use LF line endings and a final newline.
- Separate facts from assumptions: use **Verified**, **Verified locally** (local prototype run recorded in the [Local verification record](README.md#local-verification-record-2026-12-29)), **To verify**, **Proposed**, **Draft**, and **Hypothesis** consistently. State as-of dates for mutable external facts.
- Keep India-first, Asia-ready configuration boundaries intact: per-factory timezone, language, shifts/business hours, categories, criticality, SLA/escalation, notifications, and currency; no code changes for Asia later, no per-client server or hardware.
- Preserve the ownership boundary in [ADR 0002](docs/decisions/0002-engine-service.md): ODK Central holds raw evidence (not automatically immutable); PostgreSQL via the Rust API holds canonical tenant/factory/asset/ticket/cycle state and the append-only event ledger; Baserow is operational UI and owns non-engine registers/config; n8n is stateless orchestration keyed by a durable unique event ID; Redis is ephemeral and MongoDB holds a rebuildable timeline projection.
- Keep commercial claims labelled as unvalidated hypotheses. Define MRR as signed paid monthly subscriptions only; report cash collected and go-lives separately. Assumption: the “under ₹10,000 budget” is a one-time launch cash cap excluding founder time — confirm whether monthly.
- Use INR (₹), ISO dates, and the glossary in [README.md](README.md#glossary). Link to definitions instead of copying them.

## Verification

From the repository root:

```text
python tools/check_repo.py
```

Also check that every relative Markdown link resolves and that all edited files are within the task boundary.
