# FactoryBoy Baserow Integration (Draft)

Workstream C (**Baserow operational UI/config and read-only projections**) is **not built yet**. This note records a local API probe of Baserow 3.0.3 and the proposed schema/projection approach so implementation can start from verified behaviour instead of assumptions. See [docs/architecture.md](../../docs/architecture.md) for ownership rules: the Rust engine stays the sole writer of canonical ticket/asset/PM/outbox state; Baserow is the proposed operational UI and owner of non-engine configuration, with read-only projections of engine-managed fields (T4, T8, T17). For the pilot, notification recipients, escalation settings, business hours, holidays (ADR 0003), the PM register, and owner-summary schedule/snapshots (ADR 0004) are engine-owned in PostgreSQL.

## Status (2026-12-31)

- Local **Baserow 3.0.3** all-in-one Docker image (`baserow/baserow:3.0.3`) was started on `127.0.0.1:18081` in a temporary workspace outside the repository, with synthetic-only data and test credentials not stored here.
- **Probed locally:** account signup/login, workspace and database creation, table and field creation, row create/list/filter/update, database token creation and permission update, read-only token enforcement, token check, OpenAPI schema endpoint.
- **Not built or verified:** FactoryBoy tables/views, config seeding, projection sync/upsert workflow, direct-edit freeze, tenant-isolation proof, import/reconcile/cutover, export/restore completeness, deployed Baserow version/edition/licence. Those remain **To verify**.

## Local API probe (2026-12-31, synthetic data only; **Verified locally** observations for this probe, not production validation)

Deployment notes observed:

- `BASEROW_PUBLIC_URL=http://localhost:18081` (must match the Host header used by clients; requests to `127.0.0.1:18081` returned 404 from the Caddy host match), `BASEROW_CADDY_ADDRESSES=:80`, container port 80 mapped to `127.0.0.1:18081:80`.
- First boot runs many migrations and syncs templates (slow); `BASEROW_TRIGGER_SYNC_TEMPLATES_AFTER_MIGRATION=false` skips the template sync on later starts in this test setup.
- `GET /api/schema.json` returns the OpenAPI schema; `GET /api/redoc/` serves ReDoc; `GET /api/settings/` is public.

| Check | Observed result |
| --- | --- |
| Account signup | `POST /api/user/` with `{"name","email","password","language":"en","authenticate":true}` returned `200` with a user and JWT token; `POST /api/user/token-auth/` with username/password returned `{"token":"<JWT>"}`. Auth header for API calls: `Authorization: JWT <token>`. |
| Workspace and database | `GET /api/workspaces/` returned the workspace list; `POST /api/workspaces/` created one (`200`, not `201`); `POST /api/applications/workspace/{workspace_id}/` with `{"name":"...","type":"database"}` created a database application (`200`). |
| Tables | `POST /api/database/tables/database/{database_id}/` with `{"name":"Assets"}` returned `200`; with no initial data Baserow created the default fields (`Name` primary, `Notes`, `Active`) and two default rows. `GET /api/database/tables/database/{database_id}/` lists tables. |
| Fields | `POST /api/database/fields/table/{table_id}/` with `{"name":"asset_id","type":"text"}` (and `criticality` text, `is_active` boolean) returned `200`. Existing fields are listed by `GET /api/database/fields/table/{table_id}/`. |
| Row payload key names | Row endpoints default to `field_<id>` keys. Adding `?user_field_names=true` makes create/list/filter/update use field names (`Name`, `asset_id`, ...); without it, name-keyed payloads stored nulls in this probe. |
| Create/filter/update rows | `POST /api/database/rows/table/{table_id}/?user_field_names=true` created a row (`200`); `GET .../rows/table/{table_id}/?user_field_names=true&filter__asset_id__equal=fb-syn-asset-1` returned the matching row (count 1); `PATCH .../rows/table/{table_id}/{row_id}/?user_field_names=true` with `{"criticality":"low"}` partially updated it. List responses use `{count,next,previous,results}` pagination (`size`/`page`). Repeating the same filter key (`filter__asset_id__equal=a&filter__asset_id__equal=b`) returned count 0 (AND semantics); OR/`in` filtering was not probed. |
| Database token creation | `POST /api/database/tokens/` with `{"name":"...","workspace":<id>}` returned a token object with `key` and default permissions `{create:true, read:true, update:true, delete:true}`. Token auth header: `Authorization: Token <key>`; `GET /api/database/tokens/check/` returned `{"token":"OK"}`. |
| Read-only token permissions | `PATCH /api/database/tokens/{token_id}/` with `{"permissions":{"create":false,"read":[["database",<db_id>]],"update":false,"delete":false}}` returned the narrowed permissions (`200`). Listing rows with the token worked; `POST` of a row and `PATCH` of a row with that token returned **`401`** with `{"error":"ERROR_NO_PERMISSION_TO_TABLE","detail":"The token does not have permissions to the table."}` (not `403`). |
| Workspace export | `GET /api/workspaces/{workspace_id}/export/` returned `{"results":[]}` in this probe; export completeness and the correct export flow are **To verify**. |

## Proposed FactoryBoy schema (not built)

Non-engine configuration tables (Baserow-owned, per pilot factory workspace/database):

- `asset_categories` (code, label, active) — aligns with ODK `categories.csv` codes; engine assets keep their category in the asset register/config flow.
- `criticality_levels` (code, label, order) — agreed at onboarding.
- `whatsapp_optin` (recipient reference, opt-in status/date, consent note) — personal data; restricted access; pilot recipients used for dispatch are engine-owned (ADR 0003); no real data in the repo.
- `factory_settings` (currency, repeat-breakdown lookback, PM settings, report-view configuration) — values agreed at onboarding; engine profile owns timezone/language.

Read-only engine projections (populated from engine read APIs, never edited directly):

- `assets` — `engine_id` (asset UUID), name, description, line, location, criticality, qr_code, created_at; keep in sync with the engine asset register and QR replacement.
- `tickets` — `engine_id` (ticket UUID), asset_id, status, cycle_no, version, created_at, updated_at; `Closed` remains a reporting label, not a status.
- `pm_items` — `engine_id`, asset_id, description, due_date, status, completed_on, completed_by, note, created_at, updated_at.
- `notifications` — `outbox_id`, event_id, purpose, ticket_id, cycle_no, recipient (restricted), state, attempt_count, next_attempt_at, last_error, created_at, updated_at; phone numbers must not leak across factories.
- `owner_summary_deliveries` — `delivery_id`, generated_at, as_of, window_from, lookback_days, summary JSON/broken-out fields; report views/export are assembled from these plus Baserow views.

Projection approach (proposed; **To verify**):

- **Upsert:** no native upsert was probed; use `?user_field_names=true` and filter by the immutable engine ID (`filter__engine_id__equal=...`), then `POST` when absent or `PATCH` the Baserow row id when present. A stable mapping or per-table filter must be used; multi-table transaction semantics across Baserow tables are **To verify** (T8).
- **Orchestration:** a stateless n8n projection workflow (or equivalent script) reads engine read APIs and writes Baserow using a database token scoped to the projection tables; the engine never reads Baserow for ticket state (no dual writers).
- **Direct-edit freeze:** use read-only database tokens for report/UI consumers and restrict editor permissions on engine-managed fields/views; the exact Baserow view/permission mechanism is **To verify**.
- **Tenant isolation:** one Baserow workspace/database per tenant/factory with scoped tokens; a cross-tenant denial test is a go-live gate.

## To-verify register

| Item | Status | What confirms it |
| --- | --- | --- |
| Baserow deployed version/edition/licence and export/restore completeness (V3, T4). | Prior research / To verify; local probe used 3.0.3 all-in-one only | Confirm version, licence, export flow, and restore on the target deployment. |
| FactoryBoy Baserow schema (config + projection tables), views, and report definitions. | Not built | Build and verify on a non-production workspace; keep real factory data private. |
| Projection sync/upsert workflow, pagination, OR/in filters, and consistency across tables (T4, T8, T17). | Not built | Local mock/real Baserow test of create/update/replay and failure handling. |
| Direct-edit freeze for engine-managed fields and read-only token permissions for UI consumers. | Not built; token read-only enforcement observed locally (`401 ERROR_NO_PERMISSION_TO_TABLE`) | View/field permission test in the Baserow UI/API on the deployed version. |
| Tenant/factory isolation in Baserow workspaces, tokens, and views. | To verify | Cross-tenant denial test before go-live. |
| Import/reconcile/cutover from existing Baserow ticket/asset data (if any) and exit export. | To verify | One-time import/reconcile procedure tested with synthetic data. |
