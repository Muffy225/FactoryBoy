# Pilot Offer — Unvalidated Commercial Hypothesis

> **Status: Hypothesis, not a live offer.** Pricing, demand, conversion, budget interpretation, and timelines below are unvalidated. This is not a contract, quote, or legal/tax advice. Any customer terms must be reviewed by counsel before payment or data collection.

## Ideal customer profile (ICP)

- Single-site Indian SMB factory with recurring unplanned breakdowns and no trustworthy maintenance register.
- Has a clear owner/manager sponsor and an accountable maintenance supervisor or technician.
- Can nominate **10–25 critical assets** and make them available for QR labelling.
- Has at least one operator/reporter group and a maintenance responder; staff can use a smartphone with an offline form app and receive WhatsApp notifications.
- Accepts a two-week, narrow workflow pilot with an agreed first-month fee and data-processing terms.
- Is willing to attend onboarding, UAT, a short training, and the Day-14 review.

### Disqualifiers

- No named sponsor/champion or no maintenance owner.
- Cannot or will not provide a bounded 10–25 asset list, or demands plant-wide/custom workflow scope in two weeks.
- Requires sensors/PLCs, ERP, inventory, CCTV, predictive maintenance, AI autopilot, custom reports, inbound WhatsApp ticket handling, or a bespoke application.
- Refuses consent, data-processing terms, or access controls, or insists on unapproved customer-data handling.
- Procurement or budget approval cannot be completed in time for the pilot gate.
- Expects a free indefinite pilot, or treats a letter of intent/pipeline as payment.
- Requires multi-country deployment, more than one operating language at launch, or on-premise/per-client infrastructure.

## Deliverables (proposed pilot scope)

For each paid pilot factory, subject to the scope in [mvp-scope.md](mvp-scope.md):

- Configured factory profile with 10–25 critical assets, QR labels printed and couriered, and label placement guidance.
- One offline ODK breakdown form with photo capture and QR asset identification, plus raw-evidence handling and correction rules.
- Ticket workflow (`New → Acknowledged → Resolved → Verified`, with `Reopened` for Still Down/reopen and cycle numbering) and proposed role permissions.
- One escalation rule for unacknowledged tickets, plus outbound WhatsApp notifications for new/reopened tickets and escalations.
- Basic PM checklist/register with due, overdue, and completion visibility; no automatic recurrence engine.
- Short owner summary at an agreed cadence and at the Day-14 review.
- Remote onboarding, UAT against the acceptance scenarios, training, manual fallback rehearsal, and exit export/return/delete per agreement.

Deferred/out-of-scope items are listed under “Won’t” in [mvp-scope.md](mvp-scope.md#pilot-cut-must--should--wont).

## Pricing hypothesis and MRR

- **Pricing hypothesis:** ₹10,000 per factory per month. This price is not validated by customer research or willingness-to-pay testing.
- **Target:** ₹30,000 contracted MRR within **14 days**, with each customer’s first month **collected by Day 14**.
- **Base mix:** 3 factories × ₹10,000/month = ₹30,000/month.
- **Alternative mix allowed:** for example 6 factories × ₹5,000/month = ₹30,000/month, or 2 × ₹10,000 + 2 × ₹5,000 = ₹30,000/month. Any mix whose signed, paid monthly subscriptions total ₹30,000 qualifies.
- **No setup fee is assumed** in the model. If one is charged, it is cash but not MRR.

**MRR definition:** sum of **signed, paid monthly subscription fees** from pilot factories. A subscription counts only when the agreement is signed and the first monthly payment is received; unpaid invoices, verbal commitments, letters of intent, free pilots, setup/one-time fees, reimbursements, and pipeline do not count.

| Reported measure | Definition | Not counted |
| --- | --- | --- |
| **Contracted MRR** | Sum of signed, paid monthly subscription fees for active paying factories. | LOI, free pilot, setup fee, pipeline, unpaid invoice. |
| **Cash collected** | Actual customer cash received in the period, including any one-time fees if separately agreed. | Signed but unpaid amounts. |
| **Go-lives** | Factories that passed go-live readiness and are operating in production. | Configured or trained factories not yet live. |

MRR, cash collected, and go-lives are reported separately at the Day-14 review. Reaching one does not imply the others.

## 14-day plan and commercial gate

The schedule is a target hypothesis. Onboarding lead time, label delivery, and customer responsiveness can move dates. The scope remains frozen throughout.

| Days | Work | Exit check |
| --- | --- | --- |
| **0–4** | Qualify against ICP; confirm sponsor, 10–25 assets, users, escalation contact; agree scope, DPA/consent, and commercial terms; collect first-month payment; start [onboarding checklist](../templates/pilot-onboarding.md). | **Commercial gate (proposed: end of Day 4).** If there is no signed paid commitment and no credible written path to ₹30,000 contracted MRR by Day 14, stop build/customization work and focus on sales qualification. Do not add features to win an unpaid prospect. |
| **5–8** | Configure factory/assets/roles/business hours/escalation/PM register; order, print, and courier QR labels; deploy and test the ODK form; set up Baserow/n8n config and WhatsApp opt-in/templates; run internal tests. | Configuration and integration checks pass for the pilot factory; labels on site or in transit; no unresolved go-live blocker in the verification register. |
| **9–11** | Run UAT acceptance scenarios with the factory; train roles; rehearse manual fallback; complete sign-off; go live. | UAT and go-live sign-off recorded; owner summary and escalation path demonstrated; go-live counted only after sign-off. |
| **12–14** | Daily health checks, blocker fixes only, owner check-in; Day-14 review of metrics, cash/MRR/go-lives, conversion or exit, retention/export steps. | Day-14 review held; cash collected; MRR, cash, and go-lives reported separately; conversion or exit decision documented. |

The Day-4 gate is deliberately early: if paid commitment is absent, the hypothesis is failing commercially, and building more product is not the remedy.

## Onboarding prerequisites (customer responsibilities)

- Named executive sponsor and day-to-day champion; single point of contact for the two weeks.
- 10–25 critical assets with name, line/location, criticality, and QR placement locations.
- User list by role with work phone numbers and WhatsApp opt-in status; no real personal data in this repository.
- Shifts/business hours, holidays, timezone, preferred language (one language in the pilot), and escalation contact(s).
- PM checklist items and initial due dates.
- Devices and connectivity for ODK Collect, time for label placement, UAT participation, and training attendance.
- Signed pilot/subscription agreement and data-processing terms; first-month payment per agreement.

## Success, exit, and conversion terms (proposed)

**Pilot success** requires the integrity gates in [mvp-scope.md](mvp-scope.md#success-metrics-and-gates) (no duplicate transitions/notifications in UAT, isolation and restore tests, fallback rehearsal), agreed adoption metrics, a delivered owner summary, and signed paid conversion. Numeric targets are agreed at onboarding; they are not claimed results.

**Proposed conversion terms (for counsel to paper):**

- Conversion is a signed monthly subscription at a validated price, billed monthly in advance; it counts only when signed and paid. The first month’s payment counts toward the Day-14 target if collected by Day 14.
- No long-term lock-in or custom-build obligation is proposed; ongoing scope is limited to the pilot workflow plus agreed support/configuration.
- If FactoryBoy fails to meet the agreed go-live/integrity gates and the parties do not agree a remedy, the customer may exit at Day 14 with an export and a refund/credit for any prepaid unused period as stated in the agreement.
- On exit, customer data is exported/returned and deleted per the DPA and retention schedule, including backups where feasible. Data is not withheld to force conversion.
- Renewal notice, taxes, support response times, liability, and refund mechanics are open terms and must be agreed in writing before payment.

## Cost assumptions under the “under ₹10,000” caveat

The brief’s “under ₹10,000 budget” is ambiguous. **Working assumption:** it is a **one-time launch cash cap, excluding founder time**. It is not yet confirmed whether ₹10,000 is monthly, what it covers, or who bears pass-through costs. No spend should occur until the budget owner confirms the interpretation in writing.

Cost categories to confirm (no vendor prices are assumed here):

- India-region VPS/hosting, storage, backups, monitoring, and domain/TLS.
- WhatsApp business messaging: as of 2026-12-29 prior research, service-message pricing changed on 1 Oct 2026 with free service messages up to 1,000 per business number per month and templates charged; confirm India rates, taxes, and template approval with the provider before costing or promising messaging.
- QR label printing, lamination/durability, and courier to the factory.
- Devices/tablets if the customer does not provide them; default assumption is customer-provided phones/devices (confirm).
- Legal/DPA/accounting review, payment processing fees, and any software/tooling costs beyond current licences.
- If the cap is actually monthly, or must cover labels, messaging, or legal review, the plan and price may need to change. Do not treat vendor costs as zero.

## Top risks

| Risk | Why it matters | Mitigation / validation |
| --- | --- | --- |
| **No validated demand or price** | ₹30,000 MRR and ₹10,000/factory may be wrong; unpaid pilots do not validate a business. | Discovery before building; Day-4 paid-commitment gate; collect first month by Day 14; no feature work against unpaid prospects. |
| **Core interfaces may not work as needed** | Lifecycle action UI, ODK→n8n→Rust API ingress, and WhatsApp templates are unverified. The engine's PostgreSQL transactional dedupe (T12) and prototype bearer-token auth (T3 local subset) are verified locally only, in a synthetic-data prototype with no production identity/auth. | Complete the [verification register](architecture.md#integration-verification-register) before build/go-live; re-verify engine items on the target deployment; UAT acceptance scenarios; stop if a blocker cannot be fixed within scope. |
| **Privacy/legal exposure** | Photos, phone numbers, employee data, and cross-border processing can create DPDP/DPA obligations; compliance cannot be assumed. | Counsel-reviewed notice/consent, DPA, retention, access control, India-region hosting, data minimization; no real customer data before sign-off. |
| **Budget ambiguity and hidden recurring costs** | The assumed one-time ₹10,000 cap may not cover recurring hosting/messaging/labels or may actually be a monthly cap. | Written budget confirmation; track actual spend; no vendor commitments before approval; itemize pass-throughs in the agreement. |
| **Adoption friction** | QR labels fail, devices are unavailable, offline sync is not rehearsed, or staff bypass the system. | Sponsor/champion, durable labels, offline UAT, short role-based training, manual fallback rehearsal, ≥80% capture target (proposed). |
| **Two-week timeline** | Label courier, approvals, and customer responsiveness can consume the 14 days. | Narrow frozen scope; early gate; courier labels immediately after Day-4 commitment; prioritize one factory go-live over parallel customizations. |
| **Licence and lock-in** | n8n’s Sustainable Use License is not OSI open source; Baserow components/editions and exports need confirmation. | Legal review; verify export/restore; keep evidence and state portable; document exit process before payment. |
| **Founder/support capacity** | Daily checks, onboarding, and sales overlap in 14 days. | Cap concurrent pilots, standardize onboarding checklist, automate checks, and report capacity constraints early. |
