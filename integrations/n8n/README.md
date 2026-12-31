# FactoryBoy n8n Workflows

Workflow exports for the proposed FactoryBoy pilot. The repository contains two workflows: the **ODK → engine breakdown forwarding** workflow and the **notification dispatcher** workflow (engine outbox claim → WhatsApp Cloud API → outcome). Owner-summary delivery and ODK correction ingestion are **not built** (**To verify**).

**Status (2026-12-31):** both workflows are built and were tested **locally only** with n8n 3.7.7 (Docker) and the live local Rust engine stack.

- **Forwarding:** tested against a local mock ODK Central OData endpoint, a local self-hosted ODK Central instance (synthetic data, self-signed TLS), and a mock Central endpoint with reporter attribution through an ingest-service actor (see [Local verification (2026-12-31)](#local-verification-2026-12-31), [Live local ODK Central test (2026-12-31)](#live-local-odk-central-test-2026-12-31), and [Reporter attribution local test (2026-12-31)](#reporter-attribution-local-test-2026-12-31)).
- **Notification dispatcher:** tested against the live local engine plus a local stdlib stub imitating the WhatsApp Cloud API messages endpoint (`python tools/n8n_dispatch_drill.py`, 40 checks; see [Dispatcher local verification (2026-12-31)](#dispatcher-local-verification-2026-12-31)). It has **not** been called against Meta's real WhatsApp Cloud API.

Neither workflow has been imported into a deployed n8n instance, activated on a schedule, or tested against a deployed/production ODK Central or WhatsApp Cloud API version. No credentials or real configuration values are stored here.

Design and field contracts: [docs/odk-form-design.md](../../docs/odk-form-design.md). Form artifacts and media: [integrations/odk/README.md](../odk/README.md). Ownership rules: [docs/architecture.md](../../docs/architecture.md).

## Files

| Path | Purpose |
| --- | --- |
| `factoryboy-odk-forwarding.json` | n8n workflow export: polls ODK Central OData submissions for `factoryboy_breakdown`, resolves each effective `asset_code` to an engine `asset_id` via the QR lookup API, and posts the minimal ingestion body to the engine. Inactive on import. |
| `factoryboy-notification-dispatcher.json` | n8n workflow export: polls the engine notification claim endpoint, sends WhatsApp Cloud API template messages, classifies provider/network outcomes, and records `sent`/`retry`/`failed_permanent` outcomes back to the engine. Inactive on import. |

## What the workflow does

1. **Schedule Trigger** — runs every 5 minutes (editable in n8n).
2. **Build Window** — holds the `CONFIG` block (see [Configuration](#configuration)); computes the lookback start (`now` in UTC minus `lookback_minutes`, default 30) and builds the Central OData, engine QR lookup, and engine ingestion URLs. Fails immediately with an explicit message if any `REPLACE_WITH_*` placeholder remains or `lookback_minutes` is not a positive number.
3. **Fetch ODK Submissions** — `GET {central_base_url}/v1/projects/{project_id}/forms/{form_id}.svc/Submissions` with HTTP Basic auth, an explicit `Accept: application/json` header, query parameters `$filter=__system/submissionDate ge <since>` and `$top=100`, following `@odata.nextLink` pages (capped at 25 pages per run). It does not send `$orderby` (Central source check on 2026-12-31: `$orderby` with `$skiptoken` is unsupported; **To verify** on the deployed version). The explicit `Accept: application/json` header is required by ODK Central: the n8n HTTP Request node's default multi-type `Accept` header receives `406` (`406.1 Requested format not acceptable`, allowed `application/json,json`); verified against the local Central instance on 2026-12-31 and fixed in the workflow export. The two engine HTTP nodes also send `Accept: application/json`.
4. **Extract Submissions** — flattens the `value` array of every fetched page and maps only the fields the engine needs: `__id` → `submission_id`, `__system.formVersion` → `form_version`, `asset_code` → `asset_code`, `occurred_at` → `occurred_at`, and the optional form `reporter` code (trimmed; empty becomes absent). Missing or blank required values fail the run with the submission id in the message. A window with no submissions yields zero items and ends the run successfully.
5. **Lookup Asset by QR** — `GET {engine_base_url}/v1/tenants/{tenant_id}/factories/{factory_id}/assets/by-qr?qr_code=<asset_code>` with a bearer token; node retries enabled (3 attempts, 2-second wait).
6. **Build Ingest Payload** — combines the lookup response `id` (engine `asset_id`) with the submission reference fields and the `reporter` code (`null` when absent).
7. **Ingest ODK Submission** — `POST {engine_base_url}/v1/tenants/{tenant_id}/factories/{factory_id}/ingest/odk/submissions` with a bearer token and the JSON body `{submission_id, form_version, asset_id, occurred_at, reporter, actor_role: "operator_reporter"}` (`reporter` is `null` when the form row had none); node retries enabled (3 attempts, 2-second wait). `actor_id` is omitted. When `reporter` is present and differs from the token actor, the engine attributes the ticket to that reporter actor only if the token actor is an admin-flagged ingest-service actor and the reporter code is an engine actor holding `operator_reporter` in the factory; otherwise the row fails (`403 forbidden` or `400 invalid_request`) and no ticket is created (ADR 0005).
8. **Summarize Results** — one item per ingested submission: `submission_id`, `asset_id`, `event_id`, `outcome`, `replayed`, `ticket_id`, `ticket_status`.

### Data boundary

- **Sent to the engine:** submission reference (`__id`), form version, resolved engine `asset_id` (from the QR lookup), `occurred_at`, the ODK form `reporter` code (for attribution; it must equal an engine actor_id), and the fixed role context (`actor_role: "operator_reporter"` + token actor).
- **Never sent to the engine:** description, category, photo, raw QR code/asset label, device metadata. Those stay in ODK Central as raw evidence.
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
| `ODK Central web user` | HTTP Basic Auth (`httpBasicAuth`) | Fetch ODK Submissions | Username/password of a dedicated ODK Central **web user** with project access and `submission.read` permission. Central App Users are OpenRosa-only and are not used for OData. Locally (2026-12-31), the built-in project `viewer` role granted `submission.read` and Basic-auth OData worked; deployed-version role names remain **To verify**. |
| `FactoryBoy Engine Operator Token` | HTTP Bearer Auth (`httpBearerAuth`) | Lookup Asset by QR, Ingest ODK Submission | Token of a dedicated engine ingest-service actor that holds an `operator_reporter` membership in the target factory (created via the admin API: `POST /v1/actors`, `POST /v1/tenants/{tenant_id}/factories/{factory_id}/memberships`, then enabled with `POST /v1/actors/{actor_id}/ingest-service`). Each reporter code in the form's `reporters.csv` must equal an engine actor_id holding `operator_reporter` in that factory so forwarded tickets attribute to the reporter actor (ADR 0005). |

The JSON credential references (`odk-central-web-user`, `factoryboy-engine-operator`) are placeholders: after importing the workflow, create the credentials in n8n and re-select them on the three HTTP nodes (the two engine nodes share the bearer credential). Credentials are encrypted by n8n in its own data store; n8n receives no database credentials and talks only HTTP to ODK Central and the engine.

## Import and setup

**To verify** against your deployed n8n and ODK Central versions.

1. Publish the forms and media in ODK Central (outline in [integrations/odk/README.md](../odk/README.md); **To verify**).
2. Create the engine ingest-service actor, token, and `operator_reporter` membership for the target factory (admin API), enable it with `POST /v1/actors/{actor_id}/ingest-service`, and create one engine actor with `operator_reporter` membership per reporter code used in the private `reporters.csv` (globally unique, factory-prefixed IDs; ADR 0005).
3. Import `factoryboy-odk-forwarding.json` into n8n (UI **Import from File**, or CLI `import:workflow`). The workflow imports inactive.
4. Create the two credentials and select them on **Fetch ODK Submissions** (Basic) and on **Lookup Asset by QR** / **Ingest ODK Submission** (Bearer).
5. Edit the `CONFIG` block in **Build Window**, confirm the **Schedule Trigger** interval, and save.
6. Test manually with a synthetic submission in a test project/factory: check that one ticket appears in the engine (`New`, `event_id = odk:{submission_id}`), then run again and confirm replay (`replayed: true`, same ticket id, no duplicate).
7. Activate the workflow.

Local CLI notes from the 2026-12-31 tests: `n8n import:credentials` fails with `No active encryption key found` against a brand-new data directory until n8n has been started once to create/initialize its encryption key (verified in the live Central test: a short `n8n start` run on the data directory made `import:credentials` succeed); `n8n execute` requires an Execute Workflow Trigger node, so the scheduled workflow cannot be executed directly by that CLI command (use the n8n UI **Execute Workflow**, or a test copy with the trigger swapped).

## Failure handling and triage

- **Idempotent replay:** the engine derives `event_id = odk:{submission_id}`. Re-delivering the same submission (same form version, asset id, and event time) returns `200` with `Idempotent-Replay: true` and the same ticket; a differing payload for the same submission returns `409 event_id_conflict`.
- **Retries:** **Lookup Asset by QR** and **Ingest ODK Submission** have node-level retry enabled (3 attempts, 2-second wait). Overlapping scheduled runs (5-minute interval, 30-minute lookback) re-attempt failures until the submission ages out of the lookback window. Node-level retry applies to every HTTP error response, including deterministic 4xx responses such as `404`/`400`/`409`, so a failing item adds roughly 4 seconds of retry delay before the run fails.
- **Fail-fast behaviour:** node errors stop the execution on the first failing item. The next scheduled run re-fetches the whole window; items already ingested replay idempotently, while the failing submission fails again. A persistently failing submission (for example `404 not_found` for an unknown asset code, `400` for `occurred_at` more than 300 seconds in the future, or `409` conflict), or a form-version row missing a required field such as `asset_code` or `occurred_at` (which fails earlier at **Extract Submissions**), can therefore block newer submissions in the same run until it leaves the lookback window (default 30 minutes). This fail-fast, no-dead-letter tradeoff is documented as a pilot risk that must be explicitly accepted or mitigated before pilot use.
- **No dead-letter store, quarantine, or alerting is built yet.** Operator triage (**To verify**): inspect the failed n8n execution and error, identify the submission id, fix the cause (for example sync `assets.csv` with the engine asset register, make the `reporters.csv` code match a provisioned `operator_reporter` actor or enable the forwarding actor as an ingest service, correct a clock/config problem), or handle the breakdown manually per [docs/runbook.md](../../docs/runbook.md). Never edit or delete raw submissions in ODK Central. An unknown/mismatched reporter fails with `400 invalid_request`; a non-ingest-service forwarding actor asserting a different reporter fails with `403 forbidden`. Reporter attribution is fixed at first ingest (the payload digest includes actor/role, so re-forwarding the same `submission_id` with a different `reporter` returns `409 event_id_conflict` and the original attribution stands); to correct attribution after ingest, use a new linked correction submission (correction ingestion not built) or the manual procedure.
- **Pagination cap and engine rate limit:** the fetch cap is 25 pages × 100 rows = 2,500 rows per run, which is a fetch bound, not a processing target. Each submission costs two engine requests (QR lookup + ingest), and every scheduled run re-fetches and re-processes the whole lookback window, including replays. The engine applies a fixed-window per-tenant rate limit (default 120 requests/minute; see `engine/crates/api/src/config.rs`), so a window above roughly 60 submissions, or a replay backlog after an outage, will hit `429` and fail the run fast. Typical pilot volume (a few breakdowns a day) is not expected to reach this; for backfills or outage catch-up, raise the engine rate limit or reduce the window/backlog first (**To verify** against the deployed configuration). If a window exceeds the fetch cap, the remaining submissions wait for the next run.
- **Maintainer note (n8n 3.7.7):** the HTTP Request node reads pagination settings from `options.pagination.pagination` (not `options.pagination` directly), and `completeExpression` must evaluate `true` when pagination is complete. Verified locally from the n8n 3.7.7 source and test runs.

## Notification dispatcher workflow (claim -> WhatsApp Cloud API -> outcome)

The notification dispatcher workflow (`factoryboy-notification-dispatcher.json`) closes the outbox loop that the engine-side claim/outcome interface and escalation scheduler were built for ([ADR 0003](../../docs/decisions/0003-pilot-decisions.md) decision 1). It is **built and tested locally only** with n8n 3.7.7, the live local engine stack, and a local stub imitating the WhatsApp Cloud API `POST /{version}/{phone_number_id}/messages` endpoint; it has **not** been called against Meta's real Graph API or a deployed n8n instance.

1. **Schedule Trigger** - runs every 1 minute (editable in n8n).
2. **Build Config** - holds the `CONFIG` block (see [Dispatcher configuration](#dispatcher-configuration)); validates ranges and builds the claim URL, outcome URL prefix, and WhatsApp messages URL. Fails immediately if any `REPLACE_WITH_*` placeholder remains, `claim_limit` is not 1-100, `lease_seconds` is not 1-600, or a URL/template value is invalid.
3. **Claim Notifications** - `POST {engine_base_url}/v1/tenants/{tenant_id}/factories/{factory_id}/notifications/claim` with HTTP Bearer auth, `Accept: application/json`, and body `{limit, lease_seconds}`; node retries enabled (3 attempts, 2-second wait). A failed claim fails the run visibly.
4. **Prepare Messages** - validates the claim response shape; returns zero items when `count` is 0, ending the run successfully without downstream calls. Otherwise builds one item per claimed row with a digit-only recipient (`to`), a single-line summary for `ticket.new`/`ticket.reopened`/`escalation`, and the WhatsApp template payload (`messaging_product: "whatsapp"`, `type: "template"`, one `body` component with one text parameter). The summary text removes control characters, collapses whitespace, and is capped at 900 characters; the approved template must accept one body parameter (**To verify**).
5. **Send WhatsApp** - `POST {whatsapp_api_base_url}/{version}/{phone_number_id}/messages` with HTTP Bearer auth, `Accept: application/json`, and the per-item JSON body; request timeout 30 seconds; `neverError`/`fullResponse` plus `continueRegularOutput` capture HTTP errors and network failures as items instead of stopping the run. Node-level retry is intentionally **not** enabled to avoid immediate duplicate sends; retries happen through the engine outbox backoff.
6. **Classify Results** - pairs each HTTP result with its prepared item and classifies: 2xx -> `sent`; 408/429/5xx/network error -> `retry`; other 4xx -> `failed_permanent`; unexpected non-2xx -> `retry`. Provider errors are sanitized to one line (<=500 characters, no control characters) for the engine `error` field; `sent` items omit `error` and keep the provider message id when present.
7. **Record Outcome** - `POST {engine_base_url}/v1/tenants/{tenant_id}/factories/{factory_id}/notifications/{outbox_id}/outcome` with body `{result}` or `{result, error}`; `neverError`/`fullResponse` plus `continueRegularOutput` let all outcomes be attempted.
8. **Summarize** - one item per dispatched notification (`outbox_id`, `purpose`, `ticket_id`, `asset_id`, `cycle_no`, `result`, `http_status`, `provider_message_id`, `outcome_status`, `outcome_recorded`). If any outcome call returned non-2xx, the node throws after all outcome attempts so the run fails visibly with the affected outbox ids.

### Dispatcher data boundary and delivery semantics

- **Sent to WhatsApp:** recipient phone number (digit-normalized from the engine recipient), template name/language, and one template body parameter containing ticket id, asset id, cycle number, and purpose. No raw ODK evidence or reporter personal data beyond the destination number required by the provider.
- **Never sent to WhatsApp:** description, category, photo, reporter code, names, or other raw evidence.
- **Engine state stays authoritative:** the dispatcher never touches PostgreSQL; it leases rows via the claim endpoint and records outcomes via the outcome endpoint. n8n holds no durable business state.
- **Retry path:** `retry` returns the row to the engine with `retry_scheduled` and a 60-second backoff; the next scheduled run claims it again once due. After 5 attempts the engine makes the row `failed_permanent`. The default `lease_seconds` is 120 (greater than the 30-second provider timeout) so a lease does not expire mid-send; a slow/stuck execution still returns control to the engine retry path.
- **Duplicate-send risk:** if the provider accepts a message but the response is lost or times out, the run records `retry` and a later attempt may send a second message unless WhatsApp supports idempotency. This is the same provider ambiguity documented in [docs/architecture.md](../../docs/architecture.md#notification-outbox-retry-and-failure); use the manual fallback rather than blind resend when investigating (**To verify**, T5-T7).
- **Permanent provider errors:** 4xx responses other than 408/429 (for example invalid recipient or expired token) become `failed_permanent` and are visible through `GET .../notifications` for operator triage; they are not retried automatically.
- **Empty claim:** when nothing is claimable the run succeeds with zero items after **Prepare Messages**; this is expected on an idle factory or while retry backoff is pending.
- **Escalation rows:** the same workflow dispatches `escalation` rows using the same template and a single-line escalation summary; claimability/suppression is enforced by the engine. Only `ticket.new` was exercised in the local drill, so escalation dispatch through this workflow remains **To verify**.

### Dispatcher configuration

Edit the `CONFIG` object in the **Build Config** code node in your private n8n copy. Real values must never be committed to this repository.

| Key | Placeholder / default in repo | Notes |
| --- | --- | --- |
| `engine_base_url` | `REPLACE_WITH_ENGINE_BASE_URL` | No trailing slash; from an n8n Docker container use a host-reachable address such as `http://host.docker.internal:8080`. |
| `tenant_id` | `REPLACE_WITH_TENANT_UUID` | Target tenant UUID. |
| `factory_id` | `REPLACE_WITH_FACTORY_UUID` | Target factory UUID. |
| `claim_limit` | `20` | Integer 1-100. |
| `lease_seconds` | `120` | Integer 1-600; keep it greater than the 30-second WhatsApp request timeout. |
| `whatsapp_api_base_url` | `https://graph.facebook.com` | WhatsApp Cloud API base URL; override only for a local stub/test. |
| `whatsapp_api_version` | `REPLACE_WITH_WHATSAPP_GRAPH_API_VERSION` | Graph API version from the Meta app (for example `vNN.N`); confirm the current supported version and template compatibility (**To verify**). |
| `whatsapp_phone_number_id` | `REPLACE_WITH_WHATSAPP_PHONE_NUMBER_ID` | Sender phone number id from the WhatsApp Business account. |
| `whatsapp_template_name` | `REPLACE_WITH_WHATSAPP_TEMPLATE_NAME` | Name of an approved WhatsApp template with exactly one body parameter (**To verify**). |
| `whatsapp_template_language` | `REPLACE_WITH_WHATSAPP_TEMPLATE_LANGUAGE` | Approved template language code (for example `en` or `en_US`; confirm with the approved template). |

The schedule interval is set on the **Schedule Trigger** node (default 1 minute). Templates must be approved by Meta and the recipient must have opted in before WhatsApp delivery is allowed; template wording, approval, language, and opt-in/`blocked` handling are **To verify** (T5-T7).

### Dispatcher credentials

No credentials are stored in this repository. The workflow JSON references two placeholder credential ids to create privately in n8n and select on the HTTP nodes after import:

| Credential (suggested name) | n8n type | Used by | Contents / scope |
| --- | --- | --- | --- |
| `FactoryBoy Engine Dispatcher Token` | HTTP Bearer Auth (`httpBearerAuth`) | Claim Notifications, Record Outcome | Token of a platform-admin actor in the pilot: the claim and outcome endpoints are platform-admin only per [ADR 0003](../../docs/decisions/0003-pilot-decisions.md) (a least-privilege dispatcher credential is future hardening). Issue/rotate it with the engine admin API; never reuse a reporter credential. |
| `WhatsApp Cloud API Token` | HTTP Bearer Auth (`httpBearerAuth`) | Send WhatsApp | Meta WhatsApp Cloud API access token (system-user token or equivalent per the deployed setup; **To verify** in the Meta app). Sent as `Authorization: Bearer <token>` to `{whatsapp_api_base_url}/{version}/{phone_number_id}/messages`. |

### Dispatcher import and setup

**To verify** against the deployed n8n and WhatsApp Cloud API versions.

1. Create or select the platform-admin engine actor/token for the dispatcher and confirm a factory has active notification recipients configured.
2. Prepare an approved WhatsApp message template with one body variable and confirm recipient opt-in; keep the template name, language, phone number id, and Graph API version private.
3. Import `factoryboy-notification-dispatcher.json` into n8n (UI **Import from File** or CLI `import:workflow`). The workflow imports inactive.
4. Create the two bearer credentials in n8n and select them on **Claim Notifications** / **Record Outcome** (engine dispatcher credential) and **Send WhatsApp** (WhatsApp credential).
5. Edit the `CONFIG` block in **Build Config**, confirm the **Schedule Trigger** interval, and save.
6. Test manually with a synthetic ticket and a test recipient: verify `GET .../notifications` shows the outbox row moving `pending` -> `claimed` -> `sent`, and check the provider message id. Then test a non-2xx provider response path if possible.
7. Activate the workflow.

### Dispatcher failure handling and triage

- **Claim failure (401/403/5xx):** the run fails before any provider call; fix the engine URL, admin token, or engine availability. No rows are leased on a failed request.
- **Provider outcome classification:** transient (408/429/5xx/network) rows become `retry_scheduled`; permanent 4xx rows become `failed_permanent`; successful rows become `sent` with no error. Inspect `GET .../notifications` (`state`, `attempt_count`, `next_attempt_at`, `last_error`) to see the history.
- **Outcome endpoint failure:** the row remains `claimed` until its lease expires, then becomes claimable again. Because the message may already have been accepted by the provider, repeated sends are possible; triage manually and follow [docs/runbook.md](../../docs/runbook.md) before re-running. The **Summarize** node fails the execution and lists the affected outbox ids.
- **Template/recipient/auth misconfiguration:** usually surfaces as permanent 4xx (`failed_permanent`) with a sanitized provider message in `last_error`; correct the template, recipient, or WhatsApp token and use an approved manual/replay procedure if a resend is needed.
- **No dead-letter store or alerting is built yet.** Operator triage is manual via n8n execution history and `GET .../notifications`; the runbook fallback applies.

### Dispatcher local verification (2026-12-31)

**Verified locally (2026-12-31, synthetic data, n8n 3.7.7 + local WhatsApp stub + live local engine):** run `python tools/n8n_dispatch_drill.py` from the repository root with the Compose stack healthy and the `n8nio/n8n:3.7.7` image present. The drill is committed (`tools/n8n_dispatch_drill.py`); it uses a private temporary n8n data directory, synthetic credentials, and a stdlib stub server, writes nothing inside the repository, and removes its temp directory on success.

| Check | Result |
| --- | --- |
| Synthetic seed | Bootstrap admin, tenant, factory, asset, operator member/token, three `ticket.new` recipients (`+919900000001/2/3`); one ticket created three `pending` outbox rows with zero attempts. PASS |
| n8n execution | Workflow copy (Schedule Trigger swapped for Execute Workflow Trigger) imported with `import:workflow`; credentials imported privately after n8n initialized its data directory; run 1 succeeded and summarized 3 dispatched items. PASS |
| WhatsApp payloads | Stub received exactly 3 requests on `/{version}/{phone_number_id}/messages` with the configured bearer token; each had `messaging_product=whatsapp`, `type=template`, template name/language from CONFIG, one `body` component with one text parameter containing the ticket id and no newlines/tabs/4+ spaces; recipients were digit-normalized. PASS |
| Outcome classification | Provider 200 -> `sent` (provider message id captured), 500 -> `retry`, 400 -> `failed_permanent`; every outcome endpoint call returned 200. PASS |
| Engine outbox state | One row each `sent` (attempt 1, null error), `retry_scheduled` (attempt 1, sanitized `HTTP 500` error, `next_attempt_at` about 60s ahead), `failed_permanent` (attempt 1, sanitized `HTTP 400` error); errors <=500 chars. PASS |
| Immediate rerun (no claimable rows) | Execution succeeded, stopped at **Prepare Messages** with zero items, made no new provider requests, changed no outbox state, added no attempts. PASS |
| Placeholder guard | Unedited workflow copy failed at **Build Config** naming the missing CONFIG keys, with zero provider requests and no new claims. PASS |
| Drill result | `Result: PASS (n8n notification dispatcher drill; 40 checks)` |

**Not done / To verify:** not called against Meta's real WhatsApp Cloud API; template approval/language/parameter contract, opt-in and provider `blocked` handling, provider-side rate limits, delivery receipts, and provider idempotency/duplicate risk are **To verify** (T5-T7). The workflow was not imported into a deployed n8n instance, activated on a schedule, or exercised with `escalation`/`ticket.reopened` rows in the local drill (the engine claim/outcome path for those rows is covered by engine e2e sections 19-20). The real Graph API version, phone number id, and access-token shape are **To verify** on the target deployment.

## Local verification (2026-12-31)

**Verified locally (2026-12-31, synthetic data, mock Central + live local engine):**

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

### Live local ODK Central test (2026-12-31)

**Verified locally (2026-12-31, synthetic data, local self-hosted ODK Central + n8n 3.7.7 + live local engine):**

- Environment: local ODK Central Docker Compose stack built from `getodk/central` master commit `86631e1` (server submodule `e8e79703763fb06713b939f74fe010f51b39255f`; self-signed TLS, local-only ports 18080/18443), synthetic project `1`, both forms published with all three synthetic CSV media attachments, one synthetic breakdown submission with a photo attachment, and one synthetic correction submission; `n8nio/n8n:3.7.7` Docker image; live local engine stack at `http://host.docker.internal:8080`; synthetic tenant/factory/asset and an `operator_reporter` actor. Test credentials and configuration stayed outside the repository.
- Central setup exercised: admin web user created via the Central CLI; a dedicated web user created via `POST /v1/users`, granted the built-in project `viewer` role via `POST /v1/projects/1/assignments/viewer/{actor_id}` (the role includes `submission.read`), and used with HTTP Basic auth for OData. Forms uploaded as drafts, media uploaded to `draft/attachments/{name}`, drafts published, and published attachments confirmed; breakdown and correction submissions accepted, including the photo attachment.
- Workflow copy: generated privately from the committed export with live URLs/IDs and `allowUnauthorizedCerts: true` for the self-signed local certificate only; imported with `n8n import:workflow`; credentials imported with `n8n import:credentials` after initializing the n8n data directory's encryption key; executed with `n8n execute` using the test-only Execute Workflow Trigger swap.

| Check | Result |
| --- | --- |
| Form upload, media attachment, publish (both forms) | Both `factoryboy_breakdown` and `factoryboy_breakdown_correction` published with `assets.csv`, `reporters.csv`, and `categories.csv`; published attachments reported `exists: true`. PASS |
| Breakdown submission + photo | Submission accepted; OData row had `__id = uuid:{instanceID}`, `__system.formVersion = 2026123101`, top-level `asset_code`/`occurred_at` (`2026-12-31T04:00:36Z`), nested `asset_group`, `__system.submissionDate`, and `attachmentsPresent: 1`. PASS |
| OData `Accept` header | Without `Accept: application/json`, n8n's default multi-type `Accept` received Central `406` (`code 406.1`, allowed `application/json,json`); adding `Accept: application/json` returned `200`. Fixed in `factoryboy-odk-forwarding.json`; the mock Central had not enforced this. PASS after fix |
| `$filter` on `__system/submissionDate` | `GET ...Submissions?$filter=__system/submissionDate ge <since>&$top=100` returned the one synthetic row. PASS |
| First forwarding run | 1 submission extracted → QR lookup → ingest `applied`, `replayed: false`; ticket `4e9a6c32-7755-4ce6-a608-e89302aeede8` in `New`; timeline event `ticket.created` with `event_id = odk:uuid:e344fd5c-64c6-4ea0-bbd3-dc887bd04e81`, `source_form_version = 2026123101`. PASS |
| Replay run | Same window returned `replayed: true`, `outcome: applied`, same ticket id; ticket count unchanged (no duplicate). PASS |
| Correction form separation | Synthetic correction submission accepted on `factoryboy_breakdown_correction`; viewer OData on `factoryboy_breakdown` still returned exactly the one breakdown row and the correction form's OData returned only the correction row; a further forwarding run processed only the breakdown row (replay). PASS |
| Pagination (`@odata.nextLink`/`$skiptoken`) | Not exercised live (single-row result); covered only by the mock Central test. **To verify** on the deployed version. |

### Reporter attribution local test (2026-12-31)

**Verified locally (2026-12-31, synthetic data, mock Central + live local engine + n8n 3.7.7):**

- Environment: private workflow copy of `integrations/n8n/factoryboy-odk-forwarding.json` with the `reporter` mapping, mock ODK Central OData endpoint, live local engine stack, and `n8nio/n8n:3.7.7` (credentials and generated files stayed outside the repository).
- Setup: synthetic tenant/factory/asset (`fb-b4-qr-a671c618`); reporter actor `rep-a671c618` with `operator_reporter` membership; ingest-service actor `n8n-ingest-a671c618` with `operator_reporter` membership and the admin-enabled ingest-service flag; the workflow's bearer credential used the ingest-service actor's token.

| Check | Result |
| --- | --- |
| Run 1 — row with `reporter = rep-a671c618` | Execution success; ingest `applied`, `replayed: false`, `event_id = odk:uuid:b4-a671c618-1`, `ticket_id = 9083018b-46ed-4cb4-90b7-0d5eb4eee236`, status `New`. psql `event_ledger`: `odk:uuid:b4-a671c618-1 | ticket.created | rep-a671c618 | operator_reporter | uuid:b4-a671c618-1`. PASS |
| Run 2 — replay same row | Execution success; `replayed: true`, same `event_id` and `ticket_id`; psql ledger rows and tickets for the asset both remained 1. PASS |
| Run 3 — row with unknown `reporter` | n8n execution failed after node retries with engine `400 invalid_request` ("reporter must be an actor holding operator_reporter in this factory"); no ticket or ledger row created for the unknown event. PASS (expected failure path) |

**Not done / To verify:**

- Not run against a deployed/production ODK Central version. The local Central test (2026-12-31) verified OData response shape (`__system.formVersion`, nested `asset_group`, top-level `asset_code`/`occurred_at`), strict RFC 3339 `occurred_at` (`...Z`), `$filter` on `__system/submissionDate`, Basic-auth web user with the built-in `viewer` role, form upload/publish with media, and correction-form separation for single-row results; `@odata.nextLink`/`$skiptoken` pagination, `$orderby` behaviour, multi-row `$filter` edges, and deployed-version differences remain **To verify**.
- Not imported into a deployed n8n instance; local CLI import/execute was verified, but UI import, credential selection, schedule activation, execution timezone, and error notifications are **To verify**. Node-level retry behaviour was configured but not triggered in the tests.
- Deployed ODK Central web-user authentication, permissions, and role names are **To verify**; the local Central built-in project `viewer` role was granted and Basic-auth OData read succeeded (2026-12-31).
- `occurred_at` is passed through unchanged from Central; local Central serialized it as strict RFC 3339 UTC (`2026-12-31T04:00:36Z`) and the engine accepted it, while other timezone offsets and the deployed version remain **To verify**.
- Reporter identity: the workflow forwards the form `reporter` code and the engine attributes the ticket to that reporter actor when the token actor is an admin-flagged ingest-service actor and the reporter actor holds `operator_reporter` in the factory; verified locally on mock Central + live engine (2026-12-31). Deployed ODK Central reporter values, live reporter-code provisioning, and browser/device reporter selection remain **To verify**. A row whose reporter is unknown or lacks `operator_reporter` fails with `400` and blocks newer rows in the same fail-fast run; a non-ingest-service token actor sending a different reporter fails with `403`.
- Dead-letter/quarantine handling, alerting, and correction ingestion are not built (**To verify**).
- Environment-variable configuration (`N8N_BLOCK_ENV_ACCESS_IN_NODE=false`) is untested (**To verify**).
- Engine rate-limit interaction with large windows or backfills (`429` handling) is **To verify**; node retry on `429` was not tested.
- n8n auth/API/retry/execution-log/licence items remain open under verification-register T5; ODK Central items under T1/T2/T6.

## To-verify register

| Item | Status | What confirms it |
| --- | --- | --- |
| Deployed ODK Central OData response fields, dateTime serialization, pagination (`@odata.nextLink`, `$skiptoken`, and whether n8n applies the node-level `Accept: application/json` header to pagination follow-up requests), `$filter` on `__system/submissionDate`, and `$orderby` behaviour. | Partially verified locally (2026-12-31: local Central row shape, UTC `occurred_at` serialization, single-row `$filter`, and the `Accept: application/json` requirement on a single-page fetch); pagination including follow-up `Accept` header, `$orderby`, and deployed version To verify | Run the workflow against a test submission on the deployed Central version and inspect request/response. |
| Central web-user Basic auth and built-in role granting `submission.read` (App Users not used for OData). | Verified locally (2026-12-31: built-in project `viewer` role + Basic-auth OData read on local Central); deployed version To verify | Central admin UI/source on the deployed version. |
| n8n deployed-version import, credential selection, schedule activation, execution timezone, retry, and failure notification behaviour. | To verify (local CLI import/execute with n8n 3.7.7 verified 2026-12-31; deployed instance To verify) | Import and run in the deployed n8n instance. |
| `occurred_at` strict RFC 3339 offset compatibility between Central output and engine ingestion. | Verified locally for UTC `Z` output on local Central (2026-12-31); other offsets and deployed version To verify | Inspect a real Central OData row and the ingest response. |
| Reporter code → engine actor mapping and pilot identity handling. | Verified locally (2026-12-31): `reporter` forwarded; ingest-service actor flag + reporter actor attribution verified on mock Central + live engine, unknown/non-operator `400` and non-service `403`; deployed Central values, live reporter provisioning, and browser/device selection To verify | Provision reporter actors with factory-prefixed IDs matching `reporters.csv`, enable the n8n actor as ingest-service, and test a real Central submission on the deployed versions. |
| Unknown-asset, stale-form-version/missing-field, and conflict triage (dead-letter/quarantine, alerting) and runbook finalization. | To verify | Operational procedure agreed before go-live; not built. |
| Engine per-tenant rate limit (default 120 requests/minute) versus window size and backfills: two engine calls per submission, with replays re-processed every run. | To verify | Backfill/load check against the deployed engine configuration; confirm caps before pilot use. |
| Correction-form exclusion and future correction ingestion/linking. | Exclusion verified locally (2026-12-31: separate correction form published and submitted; breakdown OData returned only the breakdown row); correction ingestion/linking not built (To verify) | Confirm corrections never enter this form's OData endpoint on deployed Central; design correction workflow. |
| Env-var configuration alternative for n8n (`N8N_BLOCK_ENV_ACCESS_IN_NODE=false`). | To verify | Test on the deployed n8n version. |
| Notification dispatcher workflow: engine claim/outcome, template payload, status classification, retry backoff, rerun no-op, placeholder guard. | Verified locally (2026-12-31; `python tools/n8n_dispatch_drill.py`, 40 checks, n8n 3.7.7 + local WhatsApp stub + live local engine; synthetic data only) | Re-run the drill on changes; no real WhatsApp provider was called. |
| WhatsApp Cloud API template approval, language/parameter contract, phone number id, Graph API version, opt-in/`blocked` handling, provider limits, delivery receipts, and duplicate-send behaviour on ambiguous timeouts. | To verify (T5-T7) | Meta app/template approval plus a real provider call against a test number; confirm before claiming message delivery. |
| Dispatcher on a deployed n8n instance: UI import, credential selection, 1-minute schedule activation, execution retention/privacy, failure alerting, and least-privilege dispatcher credential. | To verify | Import and run in the deployed n8n instance; pilot dispatcher uses a platform-admin token per ADR 0003. |
| Dispatcher handling of `ticket.reopened` and `escalation` rows. | To verify (engine claimability/outbox rows covered by e2e sections 19-20; only `ticket.new` was exercised in the local dispatcher drill) | Add rows of each purpose in a local drill or provider test. |
