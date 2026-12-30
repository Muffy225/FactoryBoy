# SUUSERREADME — Your Personal FactoryBoy Build Guide

This is your private control panel for the FactoryBoy build: what exists right now, how to run and verify it, what you decide next, and a change log of every increment. It is updated **before every commit** so it always matches the repo you are looking at. It is written for you, the owner — short, factual, no filler.

Last updated: 2026-12-30 (after code commit `b2eca26`).

---

## 1. What FactoryBoy is (30 seconds)

A proposed **Factory Maintenance Registry for Indian SMB factories**: workers scan a QR label on a broken machine, a ticket is created, the supervisor acknowledges and resolves it, the operator verifies (or reports it still down), one escalation rule chases unacknowledged tickets, and the owner gets a short summary. Pilot scope is defined in [docs/mvp-scope.md](docs/mvp-scope.md).

Right now there are two layers:

1. **Documents** — the full proposed pilot (scope, architecture, offer, runbook, ADRs). Mostly *Proposed* / *To verify*.
2. **A local engine prototype (built and verified on this machine)** — a Rust HTTP API + C++ transition engine with PostgreSQL/Redis/MongoDB, running on Docker Compose against synthetic data only, on localhost only. It is **not** a pilot product: no customer, no deployment, no production auth, no UI, no ODK/Baserow/n8n/WhatsApp integration.

## 2. Current build state (what actually works)

Everything in this table is implemented and verified locally (2026-12-29 and the 2026-12-30 addenda; details and commands in [README.md](README.md#local-verification-record-2026-12-29)):

| Area | Status | Notes |
| --- | --- | --- |
| C++ transition engine | Built, 10,012 native checks pass | Pure functions, C ABI v1, exhaustive transition matrix |
| Rust workspace (core/ffi/infra/api) | Built, 34 tests pass | `cargo test --workspace` from `engine/` |
| Ticket lifecycle API | Built | Create/acknowledge/resolve/verify/still-down/reopen with cycles, idempotency by `event_id`, append-only event ledger, event-time rules, source-submission uniqueness |
| Ticket reads | Built | Ticket list (filters + keyset pagination), snapshot, MongoDB timeline |
| Directory reads + QR | Built | Tenant/factory/asset lists and details, exact QR lookup per factory, shared cursor format `v1.<unix_micros>.<uuid>` |
| Notification outbox foundation | Built | Transactional rows for `ticket.new` / `ticket.reopened`, `(event_id, purpose, recipient)` dedupe key, visibility list endpoint. **Nothing dispatches them yet** |
| Asset QR replacement | Built | Admin-only `PATCH .../assets/{asset_id}` for damaged labels (`409` on duplicate QR) |
| Prototype auth (T3 local subset) | Built | Bearer tokens (SHA-256 stored), platform admin, per-factory role memberships, bootstrap secret |
| Compose stack | Healthy | `api`, `postgres`, `redis`, `mongo` on `127.0.0.1` only; 2,470 e2e checks pass (sections 1–16) |

**Not built (do not assume it works):** WhatsApp dispatch and retry execution, escalation rule, PM register, owner summary/reports, production auth/identity (SSO/MFA/TLS), any pilot deployment, ODK/Baserow/n8n integration, tested backup/restore. All remain *To verify* in the [verification register](docs/architecture.md#integration-verification-register).

## 3. Your control panel (commands)

Run from the repository root (`D:\mains\PROJECTS\random\Random1\FactoryBoy`) in PowerShell.

```powershell
# Start / check / stop the local stack (loopback-only, synthetic data)
docker compose up -d --build --wait
docker compose ps
docker compose down        # stop (keeps data)
docker compose down -v     # stop AND DELETE all local data (reset)

# Full end-to-end test (stack must be up; ~2,470 checks, takes a few minutes)
python engine/tests/e2e.py

# Repository self-check (files, links, no secrets)
python tools/check_repo.py

# Rust tests (host-side)
$env:Path = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:Path"
Set-Location engine; cargo test --workspace; Set-Location ..

# C++ engine tests (host-side)
$env:PSExecutionPolicyPreference = 'Bypass'; powershell -File engine/native/engine/run_tests.ps1

# Look inside PostgreSQL directly
docker compose exec postgres psql -U factoryboy -d factoryboy -c "\dt"
```

Facts you should know:

- API: `http://127.0.0.1:8080` — health at `/healthz`, readiness at `/readyz`.
- Ports (localhost only): API 8080, PostgreSQL 5432, Redis 6379, MongoDB 27017.
- Auth: every `/v1/*` call needs `Authorization: Bearer <token>`. The Compose file sets a **local-only dev bootstrap secret** `factoryboy-local-bootstrap` used once to mint an admin via `POST /v1/auth/bootstrap`.
- Rate limit: 120 requests/minute per tenant scope (Redis, fails open).
- No `.env` file is ever created in the repo; config comes from the shell or Compose defaults.
- Never expose this stack publicly or put real customer data in it.

## 4. API surface (quick reference)

| Endpoint | Who can call |
| --- | --- |
| `POST /v1/auth/bootstrap`, `POST /v1/actors`, token rotate/revoke, memberships assign/remove | Platform admin (bootstrap needs the local secret) |
| `GET/POST /v1/tenants`, `GET /v1/tenants/{id}`, `GET .../factories` | Platform admin only |
| `GET .../factories/{factory_id}`, `GET .../assets`, `GET .../assets/{asset_id}`, `GET .../assets/by-qr?qr_code=...` | Factory member or platform admin |
| `PATCH .../assets/{asset_id}` (QR replacement) | Platform admin only |
| `GET/POST .../tickets`, `POST .../tickets/{id}/transitions`, `GET .../tickets/{id}`, `GET .../timeline` | Factory member (role-checked) or platform admin for reads |
| `GET .../notifications` (outbox visibility) | Factory member or platform admin |

Full contract with every field, status code, and error: [docs/architecture.md](docs/architecture.md) (endpoint table in the "Engine service vertical slice" section).

## 5. Where things live

| Path | What it is |
| --- | --- |
| `engine/crates/api` | HTTP routes, handlers, validation |
| `engine/crates/core` | Domain rules (transitions, event time, digests) |
| `engine/crates/infra` | PostgreSQL/Redis/MongoDB code, store, auth store |
| `engine/crates/engine-ffi`, `engine/native` | C++ engine and its Rust binding |
| `engine/migrations/` | SQL schema (four migrations so far) |
| `engine/tests/e2e.py` | The big end-to-end suite (16 sections) |
| `compose.yaml` | Local stack definition |
| `docs/` | Scope, architecture, offer, runbook, ADRs |
| `tools/check_repo.py` | Repo hygiene checker |

## 6. Git state

Code commits on `main` (all pushed to `github.com/Muffy225/FactoryBoy`):

| Commit | What it added |
| --- | --- |
| `dcd569d` | Clean public project tree + standalone README |
| `37208da` | Prototype bearer-token auth + membership-scoped lifecycle API |
| `7edeed1` | Ticket list API + event-time/source-submission integrity |
| `a0caefc` | Directory read APIs (tenants/factories/assets) + QR lookup |
| `b2eca26` | Notification outbox foundation + asset QR replacement |

(Doc-only commits, like the one adding this file, may sit on top; run `git log --oneline -5` for the exact tip.)

## 7. Decisions you own (open questions)

These need **your** call before more can be built — the docs deliberately do not assume answers:

1. **Notification dispatch interface** — how does the outbox get sent? (n8n polling the API? a claim endpoint? direct DB?) Blocked on T5–T7 *To verify*.
2. **Recipient + escalation config** — who receives notifications, thresholds, business hours, holidays. Docs say Baserow owns this config; nothing exists yet.
3. **Escalation trigger** — what evaluates the rule and when.
4. **Production identity/auth** — the current tokens are a local prototype only.
5. **Factory listing visibility** — currently tenant/factory *lists* are admin-only; single factory/asset reads are member-visible. Say so if you want member-visible lists.
6. **Commercial items** — pricing, budget meaning, pilot customer (all unvalidated hypotheses in [docs/pilot-offer.md](docs/pilot-offer.md)).

## 8. How changes happen (the workflow you control)

Before **every** commit, the agent must:

1. Update this file (state table, git table, change log below).
2. Pass verification: `cargo test --workspace`, `docker compose up -d --build --wait`, `python engine/tests/e2e.py`, `python tools/check_repo.py`, `git diff --check`.
3. Commit with a message matching the style above; push only when it succeeds or you push yourself.

If any step is skipped or a claim in this file stops matching reality, treat the build as unverified.

## 9. Change log

| Date | Commit | Change |
| --- | --- | --- |
| 2026-12-29 | `dcd569d` | Public repo tree, docs, engine vertical slice verified (C++ engine, Rust API, PG/Redis/Mongo, Compose, e2e sections 1–12) |
| 2026-12-30 | `37208da` | T3 prototype auth: bearer tokens, admins, per-factory memberships; e2e section 13 |
| 2026-12-30 | `7edeed1` | Ticket list API, event-time integrity, source-submission uniqueness; e2e section 14 (1,921 checks) |
| 2026-12-30 | `a0caefc` | Directory read APIs + QR lookup, keyset indexes; e2e section 15 (2,282 checks) |
| 2026-12-30 | `b2eca26` | Notification outbox foundation + asset QR replacement; e2e section 16 (2,470 checks) |
| 2026-12-30 | (this commit) | Added `SUUSERREADME.md` — this guide; no code changes |
