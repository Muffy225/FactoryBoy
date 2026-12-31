# FactoryBoy n8n Workflows

Workflow exports for the proposed FactoryBoy pilot. The only workflow here is the **ODK → engine breakdown forwarding** workflow. The notification dispatcher/WhatsApp workflow, owner-summary delivery, and correction ingestion are **not built** (**To verify**).

**Status (2026-12-31):** the forwarding workflow JSON is built and was tested **locally only** with n8n 3.7.7 (Docker), a local mock ODK Central OData endpoint, and the live local Rust engine stack on synthetic data (see [Local verification (2026-12-31)](#local-verification-2026-12-31)). It has **not** been imported into a deployed n8n instance, run against a real ODK Central instance, or activated on a schedule. No credentials or real configuration values are stored here.

Design and field contracts: [docs/odk-form-design.md](../../docs/odk-form-design.md). Form artifacts and media: [integrations/odk/README.md](../odk/README.md). Ownership rules: [docs/architecture.md](../../docs/architecture.md).

## Files

| Path | Purpose |
| --- | --- |
| `factoryboy-odk-forwarding.json` | n8n workflow export: polls ODK Central OData submissions for `factoryboy_breakdown`, resolves each effective `asset_code` to an engine `asset_id` via the QR lookup API, and posts the minimal ingestion body to the engine. Inactive on import. |

## What the workflow does

1. **Schedule Trigger** — runs every 5 minutes (editable in n8n).
2. **Build Window** — holds the `CONFIG` block (see [Configuration](#configuration)); computes the lookback start (`now` in UTC minus `lookback_minutes`, default 30) and builds the Central OData, engine QR lookup, and engine ingestion URLs. Fails immediately with an explicit message if any `REPLACE_WITH_*` placeholder remains or `lookback_minutes` is not a positive number.
3. **Fetch ODK Submissions** — `GET {central_base_url}/v1/projects/{project_id}/forms/{form_id}.svc/Submissions` with HTTP Basic auth, query parameters `$filter=__system/submissionDate ge <since>` and `$top=100`, following `@odata.nextLink` pages (capped at 25 pages per run). It does not send `$orderby` (Central source check on 2026-12-31: `$orderby` with `$skiptoken` is unsupported; **To verify** on the deployed version).
4. **Extract Submissions** — flattens the `value` array of every fetched page and maps only the fields the engine needs: `__id` → `submission_id`, `__system.formVersion` → `form_version`, `asset_code` → `asset_code`, `occurred_at` → `occurred_at`. Missing or blank required values fail the run with the submission id in the message. A window with no submissions yields zero items and ends the run successfully.
5. **Lookup Asset by QR** — `GET {engine_base_url}/v1/tenants/{tenant_id}/factories/{factory_id}/assets/by-qr?qr_code=<asset_code>` with a bearer token; node retries enabled (3 attempts, 2-second wait).
6. **Build Ingest Payload** — combines the lookup response `id` (engine `asset_id`) with the submission reference fields.
7. **Ingest ODK Submission** — `POST {engine_base_url}/v1/tenants/{tenant_id}/factories/{factory_id}/ingest/odk/submissions` with a bearer token and the JSON body `{submission_id, form_version, asset_id, occurred_at, actor_role: "operator_reporter"}`; node retries enabled (3 attempts, 2-second wait). `actor_id` is omitted, so the engine uses the token actor.
8. **Summarize Results** — one item per ingested submission: `submission_id`, `asset_id`, `event_id`, `outcome`, `replayed`, `ticket_id`, `ticket_status`.

### Data boundary

- **Sent to the engine:** submission reference (`__id`), form version, resolved engine `asset_id` (from the QR lookup), `occurred_at`, and the fixed role context (`actor_role: "operator_reporter"` + token actor).
- **Never sent to the engine:** description, category, reporter selection, photo, raw QR code/asset label, device metadata. Those stay in ODK Central as raw evidence.
- **Correction form:** `factoryboy_breakdown_correction` is a separate `xmlFormId`, so its submissions are not returned by this form's OData endpoint and are not treated as new breakdowns. Correction ingestion is not built (**To verify**).

## Configuration

Edit the `CONFIG` object in the **Build Window** code node in your private n8n instance before activating the workflow. Real values must never be committed to this repository.

| Key | Placeholder in repo | Format / example | Notes |
| --- | --- | --- | --- |
| `central_base_url` | `REPLACE_WITH_ODK_CENTRAL_BASE_URL` | `https://central.example.org` | No trailing slash; use your deployed ODK Central base URL. |
| `project_id` | `REPLACE_WITH_ODK_PROJECT_ID` | `1` | Central project id that owns the published form. |
| `form_id` | `factoryboy_breakdown` | `factoryboy_breakdown` | Keep equal to the published `xmlFormId`; do not point this workflow at the correction form. |
| `engine_base_url` | `REPLACE_WITH_ENGINE_BASE_URL` | `http://host.docker.internal:8080` | No trailing slash; from an n8n Docker container use a host-reachable address. |
| `tenant_id` | `REPLACE_WITH_TENANT_UUID` | engine tenant UUID | Target tenant. |
| `factory_id` | `REPLACE_WITH_FACTORY_UUID` | engine factory UUID | Target factory; must be in `tenant_id`. |
| `lookback_minutes` | `30` | positive number | Overlapping window; re-fetched submissions replay idempotently. |

The schedule interval is set on the **Schedule Trigger** node (default 5 minutes).

**Why a CONFIG block instead of environment variables:** on n8n 3.7.7 the Code node denies `$env` access by default (verified locally: `access to env vars denied`). Environment-based configuration would require setting `N8N_BLOCK_ENV_ACCESS_IN_NODE=false` and re-verifying HTTP-node expression access; that path is **To verify**. The placeholder guard in **Build Window** prevents accidentally running with repository placeholder values.

## Credentials

No credentials are stored in this repository. The workflow JSON references two placeholder credential ids that must be created privately in n8n and selected on the HTTP nodes after import:

| Credential (suggested name) | n8n type | Used by | Contents / scope |
| --- | --- | --- | --- |
| `ODK Central web user` | HTTP Basic Auth (`httpBasicAuth`) | Fetch ODK Submissions | Username/password of a dedicated ODK Central **web user** with project access and `submission.read` permission. Central App Users are OpenRosa-only and are not used for OData (**To verify** on the deployed version; built-in role names are **To verify**). |
| `FactoryBoy Engine Operator Token` | HTTP Bearer Auth (`httpBearerAuth`) | Lookup Asset by QR, Ingest ODK Submission | Token of an engine actor that holds an `operator_reporter` membership in the target factory (created via the admin API: `POST /v1/actors`, token rotate, `POST /v1/tenants/{tenant_id}/factories/{factory_id}/memberships`). |

The JSON credential references (`odk-central-web-user`, `factoryboy-engine-operator`) are placeholders: after importing the workflow, create the credentials in n8n and re-select them on the three HTTP nodes (the two engine nodes share the bearer credential). Credentials are encrypted by n8n in its own data store; n8n receives no database credentials and talks only HTTP to ODK Central and the engine.

## Import and setup

**To verify** against your deployed n8n and ODK Central versions.

1. Publish the forms and media in ODK Central (outline in [integrations/odk/README.md](../odk/README.md); **To verify**).
2. Create the engine actor, token, and `operator_reporter` membership for the target factory (admin API).
3. Import `factoryboy-odk-forwarding.json` into n8n (UI **Import from File**, or CLI `import:workflow`). The workflow imports inactive.
4. Create the two credentials and select them on **Fetch ODK Submissions** (Basic) and on **Lookup Asset by QR** / **Ingest ODK Submission** (Bearer).
5. Edit the `CONFIG` block in **Build Window**, confirm the **Schedule Trigger** interval, and save.
6. Test manually with a synthetic submission in a test project/factory: check that one ticket appears in the engine (`New`, `event_id = odk:{submission_id}`), then run again and confirm replay (`replayed: true`, same ticket id, no duplicate).
7. Activate the workflow.

Local CLI notes from the 2026-12-31 test: `n8n import:credentials` fails with `No active encryption key found` against a brand-new data directory until n8n has been started once to create its encryption key; `n8n execute` requires an Execute Workflow Trigger node, so the scheduled workflow cannot be executed directly by that CLI command (use the n8n UI **Execute Workflow**, or a test copy with the trigger swapped).

## Failure handling and triage

- **Idempotent replay:** the engine derives `event_id = odk:{submission_id}`. Re-delivering the same submission (same form version, asset id, and event time) returns `200` with `Idempotent-Replay: true` and the same ticket; a differing payload for the same submission returns `409 event_id_conflict`.
- **Retries:** **Lookup Asset by QR** and **Ingest ODK Submission** have node-level retry enabled (3 attempts, 2-second wait). Overlapping scheduled runs (5-minute interval, 30-minute lookback) re-attempt failures until the submission ages out of the lookback window. Node-level retry applies to every HTTP error response, including deterministic 4xx responses such as `404`/`400`/`409`, so a failing item adds roughly 4 seconds of retry delay before the run fails.
- **Fail-fast behaviour:** node errors stop the execution on the first failing item. The next scheduled run re-fetches the whole window; items already ingested replay idempotently, while the failing submission fails again. A persistently failing submission (for example `404 not_found` for an unknown asset code, `400` for `occurred_at` more than 300 seconds in the future, or `409` conflict), or a form-version row missing a required field such as `asset_code` or `occurred_at` (which fails earlier at **Extract Submissions**), can therefore block newer submissions in the same run until it leaves the lookback window (default 30 minutes). This fail-fast, no-dead-letter tradeoff is documented as a pilot risk that must be explicitly accepted or mitigated before pilot use.
- **No dead-letter store, quarantine, or alerting is built yet.** Operator triage (**To verify**): inspect the failed n8n execution and error, identify the submission id, fix the cause (for example sync `assets.csv` with the engine asset register, correct a clock/config problem), or handle the breakdown manually per [docs/runbook.md](../../docs/runbook.md). Never edit or delete raw submissions in ODK Central.
- **Pagination cap and engine rate limit:** the fetch cap is 25 pages × 100 rows = 2,500 rows per run, which is a fetch bound, not a processing target. Each submission costs two engine requests (QR lookup + ingest), and every scheduled run re-fetches and re-processes the whole lookback window, including replays. The engine applies a fixed-window per-tenant rate limit (default 120 requests/minute; see `engine/crates/api/src/config.rs`), so a window above roughly 60 submissions, or a replay backlog after an outage, will hit `429` and fail the run fast. Typical pilot volume (a few breakdowns a day) is not expected to reach this; for backfills or outage catch-up, raise the engine rate limit or reduce the window/backlog first (**To verify** against the deployed configuration). If a window exceeds the fetch cap, the remaining submissions wait for the next run.
- **Maintainer note (n8n 3.7.7):** the HTTP Request node reads pagination settings from `options.pagination.pagination` (not `options.pagination` directly), and `completeExpression` must evaluate `true` when pagination is complete. Verified locally from the n8n 3.7.7 source and test runs.

## Local verification (2026-12-31)

**Verified locally (2026-12-31, synthetic data, mock Central + live local engine only):**

- Environment: Docker image `n8nio/n8n:3.7.7`; local mock ODK Central OData endpoint (Python stdlib HTTP server, not committed) implementing `GET /v1/projects/1/forms/factoryboy_breakdown.svc/Submissions` with Basic auth, `$filter`, `$top`, `$skiptoken`, and two pages (2 rows + 1 row) with `@odata.nextLink`; live local engine stack at `http://host.docker.internal:8080`; synthetic tenant/factory/asset and an actor with `operator_reporter` membership.
- Workflow imported with `n8n import:workflow`; test credentials imported privately with `n8n import:credentials` (test-only values, not committed). Because `n8n execute` requires an Execute Workflow Trigger, the CLI test copy replaced the Schedule Trigger with an Execute Workflow Trigger; the committed workflow keeps the Schedule Trigger.

| Check | Result |
| --- | --- |
| OData pagination | Two requests (initial and `$skiptoken=1`), two pages, 3 submissions extracted. PASS |
| First forwarding run | 3 QR lookups and 3 ingest calls → `201 applied`; 3 tickets created in `New` with `event_id = odk:{submission_id}`. PASS |
| Replay of same window | 3 ingest calls returned `replayed: true`, `outcome: applied`, same ticket ids; ticket count unchanged. PASS |
| New submission added (4th) | Rows 1–3 replayed; row 4 `replayed: false` with a new ticket; ticket count 4. PASS |
| Empty result window | Execution succeeded; **Extract Submissions** returned 0 items; downstream nodes did not run; no ticket change. PASS |
| Unknown asset QR | **Lookup Asset by QR** failed with the engine `404 not_found`; execution status `error`; no ticket created. PASS (expected failure path) |
| Placeholder guard | Unedited workflow failed at **Build Window** listing the missing `CONFIG` keys; no HTTP request made. PASS |

**Not done / To verify:**

- Not run against a real ODK Central instance; live OData response shape, `__system.formVersion`, `asset_code`/`occurred_at` values, `@odata.nextLink`/`$skiptoken` behaviour, and `$filter` on `__system/submissionDate` are **To verify** on the deployed version. The expected OData shape (nested group objects, top-level calculated fields, `__system.formVersion`) was checked against central-backend source on 2026-12-31 and the local mock.
- Not imported into a deployed n8n instance; UI import, credential selection, schedule activation, execution timezone, and error notifications are **To verify**. Node-level retry behaviour was configured but not triggered in the tests.
- Real ODK Central web-user authentication, permissions, and role names are **To verify**.
- `occurred_at` is passed through unchanged from Central; whether Central serializes it as strict RFC 3339 with an offset (required by the engine) is **To verify** on a real submission.
- Reporter identity: the workflow uses one engine token actor with `operator_reporter`; mapping the form's reporter code to an engine actor is not built (**To verify**).
- Dead-letter/quarantine handling, alerting, and correction ingestion are not built (**To verify**).
- Environment-variable configuration (`N8N_BLOCK_ENV_ACCESS_IN_NODE=false`) is untested (**To verify**).
- Engine rate-limit interaction with large windows or backfills (`429` handling) is **To verify**; node retry on `429` was not tested.
- n8n auth/API/retry/execution-log/licence items remain open under verification-register T5; ODK Central items under T1/T2/T6.

## To-verify register

| Item | Status | What confirms it |
| --- | --- | --- |
| Deployed ODK Central OData response fields, dateTime serialization, pagination (`@odata.nextLink`, `$skiptoken`), `$filter` on `__system/submissionDate`, and `$orderby` behaviour. | To verify | Run the workflow against a test submission on the deployed Central version and inspect request/response. |
| Central web-user Basic auth and built-in role granting `submission.read` (App Users not used for OData). | To verify | Central admin UI/source on the deployed version. |
| n8n deployed-version import, credential selection, schedule activation, execution timezone, retry, and failure notification behaviour. | To verify | Import and run in the deployed n8n instance. |
| `occurred_at` strict RFC 3339 offset compatibility between Central output and engine ingestion. | To verify | Inspect a real Central OData row and the ingest response. |
| Reporter code → engine actor mapping and pilot identity handling. | To verify | Product/engineering decision and pilot auth design. |
| Unknown-asset, stale-form-version/missing-field, and conflict triage (dead-letter/quarantine, alerting) and runbook finalization. | To verify | Operational procedure agreed before go-live; not built. |
| Engine per-tenant rate limit (default 120 requests/minute) versus window size and backfills: two engine calls per submission, with replays re-processed every run. | To verify | Backfill/load check against the deployed engine configuration; confirm caps before pilot use. |
| Correction-form exclusion and future correction ingestion/linking. | To verify | Confirm corrections never enter this form's OData endpoint on deployed Central; design correction workflow. |
| Env-var configuration alternative for n8n (`N8N_BLOCK_ENV_ACCESS_IN_NODE=false`). | To verify | Test on the deployed n8n version. |
