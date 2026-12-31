# Pilot Onboarding Checklist (Template)

> **Usage note:** Copy this template per pilot into a private, access-controlled workspace **outside this repository**. Never commit the filled copy: it will contain customer names, phone numbers, and other personal data. Keep only this blank template in Git. Fill placeholders privately; do not create real customer records during documentation work.

## How to use

- Copy this file, then fill the pilot details and checklist with the onboarding lead and factory champion.
- **Owner** is a named person/role recorded in the private copy. **Status:** `Not started`, `In progress`, `Blocked`, `Done`, or `N/A`.
- **Gate = Yes** means the item must be `Done` (or an exception signed off) before go-live. Do not mark Done without evidence (date, test result, or approval).
- A Blocked item with Gate = Yes blocks go-live. Escalate to the sponsor/platform owner.
- References: [pilot offer](../docs/pilot-offer.md), [MVP scope](../docs/mvp-scope.md), [architecture](../docs/architecture.md), [runbook](../docs/runbook.md).

## Pilot details (fill privately)

| Field | Value |
| --- | --- |
| Factory legal/trading name and site | `[FILL]` |
| Executive sponsor / day-to-day champion | `[FILL]` |
| FactoryBoy onboarding lead / support owner | `[FILL]` |
| Pilot Day 1 / target go-live / Day-14 review | `[FILL]` / `[FILL]` / `[FILL]` |
| Commercial agreement, DPA, and budget confirmation | `[FILL status/reference]` |
| Subscription fee (INR/month) and first-month payment date | `[FILL]` |
| Factory timezone / configured language / currency | `[FILL]` / `[FILL]` / `[FILL]` |
| Support contact window and incident contact route | `[FILL — keep private]` |

## Checklist

| # | Item | Prerequisite / done when | Gate | Owner (role) | Status | Date / evidence |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | **Sponsor and champion** | Executive sponsor and day-to-day champion named; decision authority and availability for UAT and Day-14 review confirmed. | Yes | Onboarding lead | Not started | `[FILL]` |
| 2 | **Commercial, DPA, and consent** | Scope/agreement and DPA signed; consent/notice and retention schedule documented; “under ₹10,000” budget interpretation confirmed in writing; first-month payment collected before go-live, or a founder-approved exception explicitly documented (unpaid amounts do not count toward MRR). | Yes | Founder / sponsor | Not started | `[FILL]` |
| 3 | **Plant, lines, 10–25 asset list, criticality** | Plant/lines identified; 10–25 critical assets with unique asset ID, name/description, line/location, category, criticality; list approved by sponsor. | Yes | Supervisor / champion | Not started | `[FILL]` |
| 4 | **QR label plan** | Label content (asset ID/QR) tested; material/durability and quantity with spares agreed; print/courier owner and address confirmed privately; placement locations assigned; labels delivered, placed, and test-scanned to the correct asset. | Yes | Onboarding lead / supervisor | Not started | `[FILL]` |
| 5 | **Users, roles, phone numbers** | Named users mapped to proposed roles (operator/reporter, supervisor/technician, owner/manager); phone numbers and WhatsApp opt-in captured privately; engine actors provisioned with factory-prefixed IDs (`POST /v1/actors`, memberships, tokens stored outside repo); each ODK reporter has an actor whose `actor_id` matches the private `reporters.csv` code; the n8n forwarding actor holds `operator_reporter` and is flagged ingest-service (`POST /v1/actors/{actor_id}/ingest-service`); accounts/invites ready; no personal data stored in this repo. | Yes | Champion / onboarding lead | Not started | `[FILL]` |
| 6 | **Shifts, business hours, holidays, timezone** | Factory timezone, shifts/business hours, holiday calendar, configured language (one for pilot), and currency confirmed; used by escalation and owner summary. | Yes | Champion | Not started | `[FILL]` |
| 7 | **Escalation matrix (one rule)** | Unacknowledged threshold, primary escalation contact, backup contact, and after-hours handling agreed; recorded in factory config; rule matches [architecture](../docs/architecture.md#escalation-one-rule). | Yes | Sponsor / supervisor | Not started | `[FILL]` |
| 8 | **PM checklist and register** | Asset-linked PM checklist items, initial due dates, completion recorder, overdue reviewer, and owner-summary cadence agreed; register loaded and verified with supervisor. | Yes | Supervisor | Not started | `[FILL]` |
| 9 | **WhatsApp opt-in and template status** | Sender/business number ready; opt-in captured for every recipient; required templates submitted/approved; India rates/cost approved; test notification received or manual fallback documented. Actual approval/rates **To verify** with provider. | Yes | Onboarding lead / founder | Not started | `[FILL]` |
| 10 | **ODK form deploy and test** | One breakdown form with QR asset capture, photo, and required fields; target Collect version tested offline; form published for pilot users; submit-and-sync test passed; correction-as-new-linked-submission process tested; evidence access scoped. Form artifacts exist in `integrations/odk/` (built, statically validated offline, and exercised on a local self-hosted ODK Central instance) and the n8n forwarding workflow export exists in `integrations/n8n/` (locally tested against mock Central, local self-hosted Central, and the live local engine); production Central upload/publish, device UAT, and deployed forwarding remain to be completed. | Yes | Onboarding lead / engineering | Not started | `[FILL]` |
| 11 | **Engine/Baserow/n8n configuration** | Engine assets seeded via the Rust API; Baserow non-engine config, roles, escalation, PM register, report views, and read-only engine projections loaded; lifecycle action access confirmed (pilot `/action` page or approved interface behind HTTPS, or documented manual action path); transition/dedupe/outbox/escalation tests passed; credentials scoped and stored outside repo; backup configured and restore tested; no unresolved architecture verification blocker. | Yes | Engineering / onboarding lead | Not started | `[FILL]` |
| 12 | **Test tickets and UAT** | Acceptance scenarios A1–A5 in [mvp-scope](../docs/mvp-scope.md#acceptance-scenarios) plus tenant-isolation and restore checks executed with test data; champion signs results; P1 defects fixed or exception signed. | Yes | Champion / engineering | Not started | `[FILL]` |
| 13 | **Training** | Role-based training delivered: operators (QR/offline/photo/verify/Still Down), supervisors (acknowledge/resolve/outbox awareness), owner (verify/reopen/summary); attendance and quick-reference location recorded privately. | Yes | Onboarding lead | Not started | `[FILL]` |
| 14 | **Rollback and manual fallback** | [Runbook](../docs/runbook.md) fallback procedure shared; manual log owner named; fallback rehearsal completed; rollback/disable procedure for pilot workflows and data restore contact confirmed; missed-notification fallback tested. | Yes | Engineering / supervisor | Not started | `[FILL]` |
| 15 | **Go-live** | All Gate = Yes items Done or exception signed; sponsor and FactoryBoy sign-off recorded below; cutover time, support contacts, and scope communicated; go-live recorded with date. | Yes | Sponsor / founder | Not started | `[FILL]` |
| 16 | **Day-14 review** | Owner summary and metrics reviewed against agreed targets; integrity gates confirmed; contracted MRR, cash collected, and go-lives reported separately; conversion or exit decision documented; export/return/delete and retention steps scheduled. | Post-go-live | Founder / sponsor | Not started | `[FILL]` |

## Go-live sign-off

| Sign-off | Name / role (private copy only) | Decision | Date | Exceptions / notes |
| --- | --- | --- | --- | --- |
| Customer sponsor | `[FILL]` | Approve / Hold | `[FILL]` | `[FILL]` |
| Factory champion | `[FILL]` | Approve / Hold | `[FILL]` | `[FILL]` |
| FactoryBoy platform owner | `[FILL]` | Approve / Hold | `[FILL]` | `[FILL]` |
| FactoryBoy commercial owner | `[FILL]` | Approve / Hold | `[FILL]` | `[FILL]` |

**Go-live decision:** `Go / No-go` — **Date/time:** `[FILL]` — **Manual fallback ready:** `Yes / No` — **Outstanding conditions:** `[FILL]`
