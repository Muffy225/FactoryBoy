# Runbook — Draft Operating Procedure

> **Status: Draft; finalize during pilot setup.** This is a proposed procedure, not a record of a working pilot system. No pilot product is deployed; the local synthetic-data engine slice and a verification summary are in the root [README](../README.md#local-verification-record-2026-12-29) (detailed local commands are kept outside the public repository). Pilot commands, URLs, UI paths, and timings are not assumed here because the pilot interfaces are not yet validated. Complete every `[FILL]` in a private operational copy before go-live; never commit that filled copy.

Use this runbook with [architecture.md](architecture.md), [mvp-scope.md](mvp-scope.md), and the [onboarding checklist](../templates/pilot-onboarding.md). Platform-specific steps belong in a private setup annex once verified. Safety first: FactoryBoy is not a safety or emergency system; if equipment or people are at risk, the factory follows its normal emergency procedure immediately.

## Roles and contacts (fill privately at setup)

| Role | Primary `[FILL]` | Backup `[FILL]` | Notes |
| --- | --- | --- | --- |
| Incident commander / platform owner | `[FILL]` | `[FILL]` | Owns containment and communications. |
| Factory sponsor / escalation contact | `[FILL]` | `[FILL]` | Kept in factory config in Baserow; not in this repo. |
| Founder / product owner | `[FILL]` | `[FILL]` | Commercial and scope decisions. |
| Privacy / legal contact | `[FILL]` | `[FILL]` | DPA, consent, breach assessment. |
| Hosting/VPS support | `[FILL]` | `[FILL]` | Provider ticket contact and account owner. |
| WhatsApp/provider support | `[FILL]` | `[FILL]` | Template, opt-in, and delivery issues. |

## Manual fallback

**Trigger:** ODK Collect/Central unavailable or not syncing, Rust API/PostgreSQL engine service unavailable, n8n/Baserow unavailable, WhatsApp delivery failing, missed escalation, or onboarding not complete for a breakdown.

1. **Make the plant safe and report normally.** Follow the factory’s existing emergency/phone/WhatsApp procedure. Do not wait for FactoryBoy.
2. **Log the breakdown manually.** The reporter or supervisor records: local date/time, reporter, asset ID/name, description, photo if safely available, and a temporary reference. Preserve the original message/paper log.
3. **Track the response manually.** The supervisor records who acknowledged, what work was done, resolution time, who verified, and any Still Down/reopen event with local timestamps. Do not overwrite earlier entries.
4. **Back-enter after recovery** using the approved capture/re-entry path finalized at setup. Mark entries as fallback capture, preserve declared original event times separately from system entry time, and do not edit or delete raw evidence. Every distinct action gets a new `event_id`; an original ODK submission keeps its original identity.
5. **Reconcile duplicates before closing the fallback.** If the original submission later syncs, check the ledger/event ID first and do not create a second ticket for the same event. If a manual ticket already exists alongside an original submission, use the duplicate-reconciliation procedure agreed at setup (record the link; do not delete records). The reconciliation procedure is **To finalize before go-live**.
6. **Verify:** one ticket per real breakdown, every transition recorded with actor/time, evidence linked, owner/supervisor aware, and the manual log marked reconciled. If a notification failed, the [outbox](architecture.md#notification-outbox-retry-and-failure) failure and recovery are visible to support.

## Daily health checks

The support/onboarding lead performs these during the pilot; record date, checker, observations, and actions in a private operations log. Expected windows and specific check screens are defined in the setup annex.

| Check | Healthy signal | If abnormal |
| --- | --- | --- |
| ODK Central and submissions | Service reachable; expected submissions syncing; no unexplained stuck devices. | Follow manual fallback; check device connectivity/form version; escalate to platform owner. |
| Event ingestion and ledger | New submissions/actions appear in the PostgreSQL event ledger via the Rust API with outcomes; no unexplained backlog. | Inspect failed executions and decide replay per [failed-workflow replay](#failed-workflow-replay). |
| n8n workflows | Active and no unresolved failed executions. | Review failure, fix configuration, replay same event ID safely. |
| Notification outbox | No unexpected stuck/pending rows; retries and failures reviewed; blocked opt-ins handled. | Trigger manual fallback; sanitize and record error; escalate provider issues. |
| Ticket workflow | Unacknowledged cycles past threshold have an escalation attempt or fallback; no impossible states. | Check escalation evaluation, ledger outcome, and outbox; escalate. |
| PM register and owner report | Due/overdue/completion visible; summary delivered at agreed cadence. | Correct data via approved path; notify owner of delay. |
| Backups and storage | Latest backup succeeded and is within agreed freshness; capacity sufficient. | Treat as incident if restore capability is at risk; resolve before next go-live activity. |
| Access and credentials | Only expected users active; no expiring credentials or suspicious access. | Rotate/revoke per [credential rotation](#credential-rotation); preserve logs. |
| Data isolation | Spot check shows only the correct factory’s tickets, evidence, and outbox. | Stop access, treat as a privacy incident, follow containment and notification steps. |

## Failed-workflow replay

**Use when:** an n8n execution failed, a submission was received but no ticket appeared, a ticket did not transition, a ledger/outbox write is incomplete, or a delivery outcome is unknown.

1. **Record the facts:** event ID if known, ticket/cycle, outbox row, execution reference, observed state, and time. Do not guess or fabricate IDs.
2. **Inspect before acting:** check the PostgreSQL event ledger (through the Rust API or approved read-only access) for the event ID and outcome, the ticket’s current status/cycle, outbox rows, and provider status if available. Never delete ledger rows, directly edit status/cycle fields, or invent a new event ID for the same action.
3. **Branch by failure point:**
   - *Event never recorded/claimed:* re-deliver the original payload with the same event ID through the approved ingress.
   - *Event recorded but outbox/notification missing:* reconcile by creating or retrying the missing outbox row under its dedupe key using the approved support procedure; do not change ticket state again.
   - *Dispatch timeout/ambiguous provider result:* check provider-side status if possible. Do not blindly resend if the first message may have been accepted; use manual fallback until confirmed. Provider idempotency behaviour is **To verify**.
   - *Invalid transition or role rejection:* do not force it. Confirm the authorized actor and current state; use the correct action and a new event ID only if it is a genuinely different action.
   - *ODK forwarding failed (no ticket for a synced submission):* check the failed n8n execution for the submission id and error. The forwarding workflow re-fetches a lookback window on every scheduled run (default 30 minutes), so transient failures self-heal and already-ingested submissions replay idempotently (`odk:{submission_id}`). An unknown asset (`404 not_found`), future `occurred_at`, stale form version missing a required field, `429` rate-limit response on a large window/backfill, or conflict fails that run and can block later submissions in the same run until the bad submission ages out of the window; fix the underlying asset/config data or use manual fallback, and never edit or delete the raw Central submission. No dead-letter store or alerting exists yet, and this fail-fast tradeoff must be explicitly accepted or mitigated before go-live (**To verify**).
   - *Notification dispatch failed or outcome unknown:* inspect the failed n8n execution and `GET .../notifications` (`state`, `attempt_count`, `next_attempt_at`, `last_error`). The dispatcher workflow retries 408/429/5xx/network results through the engine 60-second backoff (5-attempt budget) and records other 4xx responses as `failed_permanent`; fix the template, recipient, token, or engine configuration, then use the manual fallback or an approved resend. Do not blindly resend after an ambiguous provider timeout because the provider may already have accepted the message (**To verify**, T5-T7).
4. **Replay safely** using the replay mechanism defined in the setup annex. It must call the same idempotent event path with the original event ID; n8n execution history is not state.
5. **Verify:** exactly one ledger row for the event ID, ticket state/cycle advanced at most once, exactly one active outbox row per intended notification, no duplicate escalation, and the recipient knows if an accidental duplicate message was possible. Record the incident and resolution.
6. **Escalate** to the platform owner if there is any risk of duplicate tickets, lost evidence, cross-tenant exposure, or repeated replay failure.

## Backup, export, and restore

- **Backups (schedule and retention to set before go-live):** encrypted backups of PostgreSQL engine data (canonical tenants/factories/assets, tickets/cycles, event ledger, projection outbox, notification outbox), MongoDB timeline projection (rebuildable from PostgreSQL, backed up as well), Baserow (non-engine config, PM register, report views, projections), ODK Central database plus media/forms, and n8n workflow definitions; secrets are held in the approved secret store, not plain backups. Location is India-region, access is restricted, and backup success/freshness is checked daily.
- **Export before risky changes:** take a fresh verified export/backup before form changes, configuration migrations, version upgrades, engine migrations, or credential changes, and at Day-14/exit.
- **Restore drill:** restore into an isolated environment, not straight over production. Restore data stores and media, provision secrets through the approved store, then verify: ticket/cycle/ledger counts, projection state (or rebuild MongoDB from PostgreSQL), sampled evidence links and photos, outbox state, factory configuration, and owner summary. Record scope, date, result, and gaps. Any production restore requires incident-commander approval.
- **Local drill (implemented and verified locally 2026-12-30; synthetic data only):** `python tools/backup_drill.py` from the repository root performs the whole rehearsal against the local Compose stack: it `pg_dump`s the engine database into `backups/` (git-ignored), restores the dump into a disposable `postgres:17-alpine` scratch container (no host port, always removed afterwards), and verifies the restored copy — row counts for every table (including the migration bookkeeping), table/index/trigger/CHECK-constraint counts, `event_ledger` and ticket-state fingerprints, the append-only ledger trigger, and a cycle timestamp CHECK constraint. Scratch readiness waits for the image's **final** PostgreSQL server over TCP (two consecutive probes), because a socket-based probe can report ready against the temporary init server and then see it shut down. `--backup-only` writes just the dump. The running stack is never written to. Production backup location, encryption, schedule, retention, and a restore test on the target deployment remain **To verify**.
- **Exports contain customer data.** Store encrypted and access-controlled; never commit to this repository. At exit, export ODK evidence and linked corrections, PostgreSQL engine data (tenants/factories/assets, tickets/cycles, event ledger), Baserow non-engine configuration/PM/report views, and reports; verify completeness and readability without n8n, then return/delete per DPA and retention schedule. Restore/export procedures and tools are **To verify**.

## Credential rotation

**Current implementation note (local prototype only):** the local synthetic-data engine slice has prototype bearer tokens managed by the Rust admin API (`POST /v1/actors` issues an actor + one-time token; `POST /v1/actors/{actor_id}/tokens/rotate` revokes and reissues; `POST .../tokens/revoke` revokes; only SHA-256 hashes stored), per-factory role memberships, and an optional local `FB_BOOTSTRAP_TOKEN` for admin bootstrap. `FB_ENV=production` makes the API refuse to start if `FB_BOOTSTRAP_TOKEN` is set and always disables the bootstrap endpoint; in production, provision the first platform admin with the operator-run `factoryboy-api create-admin <actor_id>` CLI against PostgreSQL (prints `{"actor":...,"token":...}` once; no Redis/MongoDB required). The `/action` pilot page keeps its bearer token only in the browser tab's `sessionStorage`; use it only over HTTPS in production, and press **Sign out** on shared devices. TLS termination at a reverse proxy, secret-manager wiring, and production identity/SSO/MFA remain **To verify** before any real deployment.

**Per-actor pilot provisioning sequence (endpoints verified locally 2026-12-31):**

1. Platform admin creates the actor and captures the one-time token: `POST /v1/actors` with `{"actor_id":"<factory-prefixed id>","display_name":"..."}`; store the token in the approved secret store, never in Git.
2. Grant the factory role: `POST /v1/tenants/{tenant_id}/factories/{factory_id}/memberships` with `{"actor_id":"...","role":"operator_reporter"|"supervisor_technician"|"owner_manager"}`.
3. For ODK reporters, make `reporters.csv` `code` equal the reporter's globally unique `actor_id` (ADR 0005). For the n8n forwarding actor, grant `operator_reporter` membership and enable ingest service: `POST /v1/actors/{actor_id}/ingest-service` (platform admin; `DELETE` removes it). Without the flag, a `reporter` different from the token actor is rejected with `403`.
4. Confirm the actor's own view with `GET /v1/me`; rotate or revoke with steps below on team change or suspected exposure.
5. Run `docker compose run --rm --no-deps api create-admin <actor_id>` only when a fresh production database has no admin; it rotates that actor's tokens and prints a new token once.

**Triggers:** scheduled rotation (cadence agreed at setup), team member change, suspected exposure, lost device, vendor requirement, or pilot exit.

1. Identify the credential owner, systems that consume it, and required scope from the private credential inventory (not stored here).
2. Create the replacement in the approved secret store; use least privilege and avoid shared accounts.
3. Update the consuming component and any approved automation that needs it; keep the old credential active only as long as required for a controlled cutover.
4. Verify the component works and logs show expected authentication; revoke the old credential.
5. Confirm failure of the old credential and review logs for unexpected use. Record date, owner, and systems rotated in the private ops log — never record the secret itself.
6. On suspected exposure, contain first (revoke/disable), preserve relevant logs, follow the incident process, and rotate adjacent credentials as needed.

## Incident handling and contacts

Examples: suspected data exposure or cross-tenant visibility, lost/duplicate tickets, prolonged outage, compromised credential, or a privacy complaint.

- **Contain and protect people first.** Use manual fallback, disable affected workflow/credential if needed, and preserve logs and evidence. Do not destroy evidence.
- **Notify** the incident commander, platform owner, and privacy/legal contact using the private contact table. The incident commander informs the factory sponsor per the DPA/agreement; do not promise notification timelines without counsel confirmation.
- **Recover** using approved restore/replay/rotation steps, verify integrity, and record an after-action note with follow-up owners.
- **No public disclosure** of customer names or personal data; statutory/contractual notifications are handled with counsel.
- Contact fields are placeholders in this repo; the private filled copy is required before go-live.

## AI off-switch

- **Current state:** AI is default-off and deferred for the pilot. No AI feature should be enabled, and breakdown/ticket workflows must not depend on one. Optional local Ollama triage is not deployed.
- **If any AI capability is later approved:** document its enable/disable control, credential/network access, and fallback before use. Every AI output is advisory; a human confirms any ticket status change.
- **Off procedure (future; implementation To be built):** disable the approved AI feature flag/workflow, stop or isolate the local AI service as defined in that build, and revoke any AI-specific credentials/network access. Do not change unrelated ticket state.
- **Verify:** no new AI requests occur, advisory fields stop updating, and breakdown capture, notifications, escalation, and reporting continue through the non-AI path. Record the time, actor, reason, and verification in the private ops log.

## End-of-pilot exit

At Day-14 exit or non-conversion: freeze configuration changes, export customer data, return it per agreement, revoke user and integration credentials, and delete customer data (including backups where feasible) within the agreed retention period. Confirm deletion/return in writing to the sponsor and record completion in the private ops log. Retention durations and deletion evidence are **To verify** with counsel/customer before go-live.
