---
name: odk-form-design
description: Use when designing, reviewing, or testing the FactoryBoy offline ODK Collect breakdown form, QR asset capture, evidence rules, corrections, or form versioning.
---

# ODK Form Design

Use this skill when designing, reviewing, or testing the FactoryBoy breakdown form in ODK Collect and its raw evidence handling in ODK Central.

The pilot needs one offline breakdown form for the 10–25 critical assets. Exact ODK features, widget types, QR prefill behaviour, and API details are **To verify** against the target Collect/Central versions (see T1 and T2 in the [integration verification register](../../../docs/architecture.md#integration-verification-register)); do not assume or invent widget syntax, deep links, or API paths. Scope comes from [docs/mvp-scope.md](../../../docs/mvp-scope.md) and evidence rules from the [architecture ownership matrix](../../../docs/architecture.md#source-of-truth-matrix).

## Design rules

1. **Offline-first.** The form must work with no connectivity and sync later. Nothing in the form depends on a live lookup to Baserow, n8n, or WhatsApp. When devices or sync are unavailable, the manual fallback in [docs/runbook.md](../../../docs/runbook.md#manual-fallback) applies.
2. **Stable asset key.** Every pilot asset has one opaque, stable `asset_id` printed as its QR label and never reused for another asset. A scanned QR and a manually entered asset ID must resolve to the same asset.
3. **QR scan plus manual fallback.** The primary path is scanning the asset QR label. Always keep a manual fallback (manual asset ID entry and/or selection from the configured asset list, mechanism To verify) for damaged labels, poor lighting, or camera failure. Validate that the asset is on the factory's active asset list before submission.
4. **Minimal fields.** Collect only what the workflow needs:
   - asset (from QR scan or manual fallback);
   - description of the problem (and the agreed category if the form includes one);
   - photo (part of the minimal field set; required or strongly expected per [docs/mvp-scope.md](../../../docs/mvp-scope.md), with exact form enforcement confirmed at build — To verify);
   - reporter identity (select the named reporter; no free-text phone numbers);
   - timestamp (see rules below).
   Do not add fields for sensors, downtime start/stop, cost, spare parts, or other out-of-scope data.
5. **Required evidence and validation.** Asset must resolve to a configured active asset; description must be non-empty; reporter must be selected; photo is part of the minimal field set and is required or strongly expected per [docs/mvp-scope.md](../../../docs/mvp-scope.md), with exact form enforcement confirmed at build (To verify). Show validation messages in the factory's configured language. Never put secrets, phone numbers, or customer data in choice lists.
6. **Timestamp and timezone.** Capture the event time on the device when the breakdown is reported and store with timezone (UTC recommended in storage, displayed in the factory timezone from Baserow config). Keep the declared `occurred_at` (when it happened, including fallback-declared time) separate from `received_at` (when orchestration received the submission). Do not silently assume devices have accurate clocks: check clock behaviour during setup and treat clock skew as a To-verify risk for escalation and metrics.
7. **Corrections are new linked submissions.** Never edit or delete an original submission. A correction is a new submission that references the original `instanceID`/submission, states the reason and corrected values, and records who submitted it and when. The original remains in ODK Central and both records stay linked. Workflow-affecting corrections become new events with new `event_id`s.
8. **Form versioning.** Publish and name each form version; ensure every submission carries the form version. Test changes on a non-production form first and take a verified export/backup before changing forms used by pilot users. Do not overwrite history to fix a form bug; current ticket state is in PostgreSQL via the Rust API and raw submissions stay in ODK Central.
9. **Privacy minimization.** Collect the minimum personal data. Brief users to keep faces, ID documents, whiteboards, and customer information out of photos and descriptions. Restrict ODK Central access by role and tenant/factory; do not place personal data in form names or choice lists. Consent, retention, and DPA terms must be in place before real customer data.
10. **One submission is not a lifecycle.** The ODK `instanceID` identifies only that raw submission and may seed the creation event ID. Later actions (acknowledge, resolve, verify, Still Down, reopen) are not ODK submissions by default and need their own durable unique event IDs.

## Tests before go-live

Run these with test data during form UAT and record evidence:

- [ ] **Offline capture:** submit with no connectivity, then sync when connectivity returns; ticket creation follows.
- [ ] **Duplicate sync:** deliver the same submission more than once, including retries; exactly one ticket, ledger row, and creation notification result.
- [ ] **QR scan and manual fallback:** correct QR resolves to the right asset; damaged/unreadable QR falls back to manual entry; unknown asset ID is rejected.
- [ ] **Low storage / low resources:** form still installs and captures with little free storage and limited battery; photo size is manageable. Record device and form version.
- [ ] **Shared device:** multiple reporters share one device without losing the correct reporter identity or exposing another reporter's draft data.
- [ ] **QR prefill against the target Collect version:** verify scan/prefill behaviour on the exact target version. This is **To verify**, not assumed.
- [ ] **Timestamp and timezone:** captured times, factory-timezone display, and device clock skew behaviour are understood and recorded.
- [ ] **Correction link:** a correction submission references the original `instanceID` with reason and corrected values, and the original remains intact.
- [ ] **Privacy and access:** ODK Central access is restricted to the correct factory/roles; test photos and descriptions contain no unnecessary personal data.

## Checklist

- [ ] One form, one purpose, one factory/site, 10–25 assets.
- [ ] Asset key is stable and QR-first with a manual fallback.
- [ ] Fields are minimal; evidence and validation rules are stated.
- [ ] No invented ODK widget, deep-link, or API syntax.
- [ ] Corrections and form changes never edit or delete raw evidence.
- [ ] `python tools/check_repo.py` passes after doc or form-note changes.
