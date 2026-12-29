# FactoryBoy

FactoryBoy is a proposed **Factory Maintenance Registry** for Indian SMB factories: offline QR-based breakdown capture, ticket routing and escalation, a basic preventive-maintenance (PM) register, and short owner reporting. Optional local AI triage is deferred and off by default. FactoryBoy is unrelated to the Python `factory_boy` library.

**Status (2026-12-29):** Barebones documentation only. There is no running product, deployment, pilot customer, revenue, or validated vendor integration. Stack choices are proposed. The 14-day ₹30,000 contracted MRR target is an unvalidated hypothesis and has not been achieved.

## Ideal customer profile (ICP)

Single-site Indian SMB factories that:

- have recurring unplanned breakdowns and rely on paper, phone calls, or WhatsApp to report them;
- can name an owner/manager sponsor and a maintenance supervisor or technician;
- can nominate **10–25 critical assets** for a narrow two-week pilot; and
- have operators and supervisors who can use a smartphone with the offline capture app and receive WhatsApp notifications.

Full ICP and disqualifiers: [docs/pilot-offer.md](docs/pilot-offer.md).

## Pilot offer and commercial hypothesis

> **Unvalidated hypothesis — not an offer, forecast, or result.** Pricing, budget, conversion, and timelines must be confirmed with customers and counsel.

- **Target:** ₹30,000 contracted MRR within 14 days, with the first month collected by Day 14.
- **Hypothesis mix:** 3 paid factories × ₹10,000/month = ₹30,000/month. An alternative mix such as 6 × ₹5,000/month is allowed. The pricing itself is not validated.
- **MRR definition:** signed, paid monthly subscription only. Excludes letters of intent, free pilots, setup fees, and pipeline.
- **Reporting:** contracted MRR (signed paid subscriptions), cash collected, and go-lives are reported separately; none is implied by the other.
- **Budget caveat:** “under ₹10,000 budget” is ambiguous. Current assumption: a **one-time launch cash cap**, excluding founder time. Confirm whether it is monthly and what it must cover. No vendor prices are assumed in these docs.

Details: [docs/pilot-offer.md](docs/pilot-offer.md), [docs/mvp-scope.md](docs/mvp-scope.md), and [docs/decisions/0001-stack.md](docs/decisions/0001-stack.md).

## Repository map

| Path | Purpose |
| --- | --- |
| [AGENTS.md](AGENTS.md) | Read order, source-of-truth precedence, and working guardrails for agents and contributors. |
| [docs/README.md](docs/README.md) | Documentation index and glossary/convention pointers. |
| [docs/mvp-scope.md](docs/mvp-scope.md) | Pilot scope, ticket workflow and roles, evidence rules, PM minimum, metrics, and acceptance scenarios. |
| [docs/architecture.md](docs/architecture.md) | Proposed system context, ownership boundaries, idempotency, notifications, security, deployment, and verification register. |
| [docs/pilot-offer.md](docs/pilot-offer.md) | Unvalidated commercial offer, ICP, pricing hypothesis, 14-day plan, gates, and risks. |
| [docs/runbook.md](docs/runbook.md) | Draft operating procedures for fallback, health checks, replay, backup/restore, credentials, and AI off-switch. |
| [docs/decisions/0001-stack.md](docs/decisions/0001-stack.md) | Proposed stack decision record. |
| [templates/pilot-onboarding.md](templates/pilot-onboarding.md) | Blank per-pilot onboarding checklist; copy outside the repo before filling. |
| [.opencode/README.md](.opencode/README.md) | OpenCode guidance, instruction sources, and the local skills index. |
| [tools/README.md](tools/README.md) | Repository checker coverage, limitations, and indexing/search notes. |

## Local checks

From the repository root:

```text
python tools/check_repo.py
```

`python tools/check_repo.py` checks required files, `opencode.json`, skill frontmatter, local links, env hygiene, and a limited secret scan; see [tools/README.md](tools/README.md) for exact checks and limitations. There are no product install, start, or deploy commands yet.

## Documentation conventions

- Use **relative Markdown links** and keep them resolving. Link to another document instead of duplicating a definition.
- Label the knowledge type: **Verified** (requires an as-of date and a recorded source), **Prior research (source to record)** (un-cited desk research; not yet Verified), **To verify**, **Proposed**, **Draft**, or **Hypothesis**. External facts cited in these docs are prior research as of 2026-12-29, not tests of the selected versions, and are not marked Verified until a primary source is recorded.
- Proposed means not built or validated. Acceptance scenarios describe intended behaviour, not test results.
- Never put secrets, credentials, customer data, phone numbers, or personal absolute paths in the repository. Filled onboarding checklists stay outside version control.
- Use INR (₹), ISO dates, and the canonical ticket terms in the glossary below.

## Glossary

| Term | Meaning in these docs |
| --- | --- |
| **Tenant / factory** | A paying or pilot customer organization and one plant/site. Isolation is required between tenants and between factories of one tenant. |
| **Asset** | A critical machine, line, or maintainable item in a factory’s pilot asset list. |
| **Ticket** | The durable record of one reported breakdown problem for an asset; it can contain multiple work cycles. |
| **Cycle** | One attempt to acknowledge and resolve a ticket, numbered from 1. Every cycle must be acknowledged before it can be resolved. |
| **Verified** | The normal successful end state of a cycle, reached from `Resolved` by an authorized verification action. |
| **Closed** | Reporting-only label for a ticket whose current cycle is `Verified` with no open cycle. It is **not** an editable ticket status. |
| **Reopened** | Ticket status that starts a new work cycle after `Still Down`, failed verification, or recurrence; requires fresh acknowledgement. |
| **Event** | An immutable, uniquely identified fact about a ticket or notification, used for idempotent processing and audit. |
| **Event ledger** | The Baserow record of processed event IDs and outcomes; the basis for deduplication by stateless orchestration. |
| **Outbox** | Durable queue of pending notifications, with delivery state, decoupled from ticket transitions. |
| **PM** | Preventive maintenance: the pilot’s asset list plus a checklist/register of due, overdue, and completed items, without an automatic recurrence engine. |
| **MRR** | Monthly recurring revenue from signed, paid monthly subscriptions. Free pilots, LOIs, setup fees, and pipeline are excluded. |
