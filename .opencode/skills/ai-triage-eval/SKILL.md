---
name: ai-triage-eval
description: Use when discussing or planning FactoryBoy's deferred, default-off local Ollama triage, including its data boundary, evaluation set, metrics, gates, logging, and rollback.
---

# AI Triage Evaluation

Use this skill when discussing or planning the optional local AI triage for FactoryBoy: its status, data boundary, evaluation set, metrics, gates, logging, and rollback.

## Status: default off and deferred

- AI triage is **default-off and deferred for the 2-week pilot** and is not in the launch path. The pilot must work completely with AI disabled.
- Local Ollama is optional and later only. No AI feature is deployed for the pilot, and no model names, prompts, API endpoints, hardware claims, or accuracy claims are selected now; those require a decision and measurement first.
- Any proposal to enable AI needs an explicit scope/ADR update and must respect the guardrails in [AGENTS.md](../../../AGENTS.md) and [docs/mvp-scope.md](../../../docs/mvp-scope.md). It is not a pilot acceptance criterion.
- Reference points: [AI off-switch](../../../docs/runbook.md#ai-off-switch), [ADR 0001](../../../docs/decisions/0001-stack.md), and verification item T10 in the [integration verification register](../../../docs/architecture.md#integration-verification-register).

## If enabled later (proposed constraints)

1. **Local only.** Run on approved local or India-region infrastructure using Ollama. No cloud AI or external inference service; customer data never leaves the approved local data boundary.
2. **Asynchronous and non-blocking.** Triage runs after ticket creation, off the critical path. Ticket creation, transition, escalation, and notification never wait on AI and never fail because AI is slow or unavailable. A timeout or error leaves the ticket unchanged with advisory fields empty.
3. **Suggestion-only output.** Output is limited to an advisory suggested category, suggested priority, and short summary, clearly labelled as a suggestion. It never writes ticket status, cycle, actor, timestamps, or PM records.
4. **Human confirmation required.** A person must explicitly accept or reject any suggestion before a field changes. Never auto-dispatch work, never auto-downgrade priority or criticality, never auto-close/verify/resolve/reopen/acknowledge, and never suppress, delay, or reroute escalation or notifications.
5. **No autonomous action.** No auto-routing, auto-assignment, or changes to PM, reports, or configuration. Unknown or low-confidence cases should abstain rather than guess.

## Data boundary and privacy

- Process only the minimum ticket fields needed (for example description and asset category context). Do not send reporter phone numbers, identities, photos, or unrelated customer data without explicit approval.
- Keep tenant/factory data isolated; no cross-tenant or cross-factory prompts, caches, or fine-tuning data.
- Log prompts/outputs only where approved, with redaction and access controls; apply the agreed retention schedule and DPA terms.
- Document processing location, hardware, access, and deletion behaviour before any real data is processed; DPDP/DPA review applies as for the rest of the stack.

## Evaluation before any enablement

- **Golden set:** build a consented or synthetic labelled set; no real customer data without consent and DPA coverage. Freeze a versioned set and record labelers and labelling date.
- **Label taxonomy:** use the factory's configured categories and priority definitions (from Baserow configuration). Include edge cases, ambiguous reports, non-English/mixed-language reports only if that language is in scope, and explicit "insufficient information / abstain" labels.
- **Split discipline:** keep a held-out test split separate from any development or prompt-tuning examples; avoid duplicates and leakage.
- **Metrics (define thresholds before measuring, not after):**
  - category accuracy overall and per category;
  - **under-triage rate** — true urgency higher than suggested priority; this is the primary safety metric and must be near zero with a pre-agreed ceiling;
  - over-triage rate for balance;
  - abstention rate and whether abstentions land on genuinely ambiguous tickets;
  - latency (median and tail) for asynchronous triage and for the ticket workflow with AI on and off;
  - hardware and running cost gates within the approved budget and India-region/on-premises constraints;
  - human acceptance, edit, and rejection rates as a usability signal, not a substitute for accuracy.
- **Gates before enablement:** frozen golden set, thresholds met, hardware/cost gates met, privacy and data-boundary review complete, off-switch tested, human-confirmation flow tested, and no regression in ticket workflow, escalation, or notification delivery.

## Logging and rollback

- Record only what is needed for evaluation and audit: suggestion, confidence/abstention, config/model/prompt version, latency, and the human decision (accepted, edited, rejected, abstained). Do not log secrets or unnecessary personal data.
- Keep AI logs separate from the ticket event ledger; AI suggestions are never events or state transitions.
- **Off-switch / rollback:** disable the approved feature flag or workflow, stop or isolate the local AI service as defined in that build, and revoke AI-specific access. Verify no new AI requests occur and that breakdown capture, tickets, notifications, escalation, reporting, and PM continue through the non-AI path. Follow the [AI off-switch procedure](../../../docs/runbook.md#ai-off-switch).

## Checklist for any AI proposal

- [ ] Explicitly states AI is default-off, deferred for the pilot, and outside the launch path.
- [ ] No invented model names, prompts, API paths, or performance claims; unknowns marked **To verify**.
- [ ] Local-only data boundary and minimal fields stated; privacy/DPA review noted.
- [ ] Suggestions only, human confirmation required, no auto-dispatch, downgrade, close, or escalation suppression.
- [ ] Consented/synthetic golden set, label taxonomy, metrics, and pass/fail gates defined before measuring.
- [ ] Logging, retention, and rollback/off-switch covered.
- [ ] `python tools/check_repo.py` passes after doc changes.
