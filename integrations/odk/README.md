# FactoryBoy ODK Forms

Build tooling, generated XLSForms, and synthetic media templates for the FactoryBoy breakdown report and its linked correction form. Design rationale, field tables, media contracts, asset resolution, ingestion mapping, and the UAT matrix are in [docs/odk-form-design.md](../../docs/odk-form-design.md). Scope and evidence rules come from [docs/mvp-scope.md](../../docs/mvp-scope.md); raw evidence stays in ODK Central per [docs/architecture.md](../../docs/architecture.md#source-of-truth-matrix).

**Status (2026-12-31):** forms are built and validated **offline locally** with pyxform 5.0.0 and the ODK Validate jar (see [Rebuild and validate locally](#rebuild-and-validate-locally)), and were uploaded, published with their three synthetic media attachments, and exercised with synthetic submissions on a **local self-hosted ODK Central instance** (Docker Compose, self-signed TLS; see [Live local ODK Central test (2026-12-31)](#live-local-odk-central-test-2026-12-31)). They are **not** deployed to a production ODK Central instance and are **not** device-tested on ODK Collect; see [Not yet done / To verify](#not-yet-done--to-verify). The ODK→engine n8n forwarding workflow is in [integrations/n8n/README.md](../n8n/README.md) (built and locally tested against a mock Central endpoint, the local Central instance, and the live local engine; not deployed).

## Artifact inventory

| Path | Purpose | Attachment? |
| --- | --- | --- |
| `factoryboy_breakdown.xlsx` | Main breakdown report XLSForm (`form_id` `factoryboy_breakdown`, version `2026123101`). | No (source workbook/input to Central upload). |
| `factoryboy_breakdown.xml` | Generated XForm XML for the main report. | No (form definition input to Central upload). |
| `factoryboy_breakdown_correction.xlsx` | Linked correction XLSForm (`form_id` `factoryboy_breakdown_correction`, version `2026123101`). | No (source workbook/input to Central upload). |
| `factoryboy_breakdown_correction.xml` | Generated XForm XML for the correction form. | No (form definition input to Central upload). |
| `media/assets.csv` | Synthetic asset list template; `name` must equal the engine asset `qr_code`. | **Yes** — attachment name `assets.csv`. |
| `media/reporters.csv` | Synthetic reporter list template; opaque code + display name only. | **Yes** — attachment name `reporters.csv`. |
| `media/categories.csv` | Synthetic category list template. | **Yes** — attachment name `categories.csv`. |

- The three CSV files under `media/` are **form media attachments** in ODK Central. Their basenames (`assets.csv`, `reporters.csv`, `categories.csv`) must stay exact because the XForms reference them as `jr://file-csv/<name>.csv`; the `media/` folder in this repository is only where the build script places the synthetic placeholders.
- All three files use the header `name,label`. Real per-factory lists are generated privately, must not be committed to this repository, and must never contain phone numbers, customer names, or other personal/customer data. The committed rows are synthetic placeholders (`fb-syn-*`, `R01`/`R02`, `mechanical`/`electrical`/`other`).
- Do not hand-edit generated `.xlsx`, `.xml`, or media files; regenerate them with [tools/build_odk_forms.py](../../tools/build_odk_forms.py). The build is deterministic (fixed workbook metadata, fixed zip entry timestamps, LF line endings, final newline).

## Rebuild and validate locally

The build script is [tools/build_odk_forms.py](../../tools/build_odk_forms.py) and can be run from the repository root or any working directory (it resolves the repository root from its own location).

**Requirements:**

- Python 3.9+ (verified locally on Python 3.14.6).
- `openpyxl` for XLSX authoring and `pyxform` for XLSX → XForm conversion. Verified locally with `openpyxl==3.1.5` and `pyxform==5.0.0`; other versions are **To verify**.
- For validation: Java on `PATH` plus the ODK Validate jar. By default the script locates `ODK_Validate.jar` inside the installed pyxform package (`pyxform/validators/odk_validate/bin/ODK_Validate.jar`); override with `--odk-validate-jar PATH`. Verified locally with Java 25.0.1.

**Commands (run from the repository root):**

```powershell
python -m pip install openpyxl==3.1.5 pyxform==5.0.0
python tools/build_odk_forms.py --validate
```

Other options:

```powershell
python tools/build_odk_forms.py                                     # build XLSX, XML, and synthetic CSVs only
python tools/build_odk_forms.py --validate --odk-validate-jar PATH  # explicit jar; implies --validate
python tools/build_odk_forms.py --out-dir PATH                      # write XLSX/XML to PATH and CSVs to PATH/media
python tools/build_odk_forms.py --force                             # overwrite existing media/*.csv with synthetic placeholders
```

**Behaviour and validation notes:**

- The script writes `factoryboy_breakdown.xlsx`, `factoryboy_breakdown.xml`, `factoryboy_breakdown_correction.xlsx`, `factoryboy_breakdown_correction.xml`, and creates `media/{assets,reporters,categories}.csv` only when missing, into `integrations/odk/` by default. Existing media CSVs are kept unless `--force` is given, so private per-factory lists in an `--out-dir` are not silently replaced by synthetic placeholders.
- pyxform conversion uses `validate=False` intentionally. On this Windows environment pyxform's built-in `validate=True` invocation fails with an empty `ODKValidateError` (pyxform strips the environment when it launches Java). Instead, the script runs the ODK Validate jar directly for each generated XForm:

  ```powershell
  java -Djava.awt.headless=true -jar <ODK_Validate.jar> <xform.xml>
  ```

- The script prints pyxform warnings (and fails if any are reported), fails on conversion errors or non-zero validator exits, and clearly reports missing dependencies (`openpyxl`, `pyxform`, `java`, or the Validate jar).
- Missing dependencies: install the packages listed above for the Python interpreter you use to run the script. `--validate` requires Java on `PATH` and the jar.

**Verified locally (2026-12-31, offline only):** `python tools/build_odk_forms.py --validate` exited `0`; pyxform reported no warnings for either form; direct ODK Validate exited `0` with `>> Xform parsing completed!` and `>> Xform is valid!` for both `factoryboy_breakdown.xml` and `factoryboy_breakdown_correction.xml`. Repeat builds were byte-identical. This is offline artifact validation only, not device or Central validation.

## Per-factory customisation

Real factory lists are private and must not be placed in this repository.

1. **Build the forms** with `python tools/build_odk_forms.py` (or use the checked-in generated XML as the form definition). Existing `media/*.csv` files are preserved by default; the script writes the synthetic placeholder CSVs to `media/` only when they are missing, and `--force` overwrites them with synthetic placeholders. Do not overwrite those with real data inside the repository.
2. **Prepare private media CSVs** in a private working directory outside the repository, keeping the exact basenames and header:
   - `assets.csv`: `name` must equal the engine asset `qr_code` for that factory (the engine QR lookup trims to 1–200 characters and matches exactly, case-sensitive); `label` is the display name shown in the form. Include only the factory's configured active assets and keep the list in sync with the engine asset register.
   - `reporters.csv`: `name` is a stable opaque reporter code and `label` is the display name. Never include phone numbers, email addresses, customer names, or other customer data. Use a globally unique, factory-prefixed code (e.g. `f1-r01`) and provision a matching engine actor with that exact `actor_id` and `operator_reporter` membership in the factory; the workflow forwards the code as `reporter` and the engine attributes the ticket to that actor when the n8n actor is flagged ingest-service ([ADR 0005](../../docs/decisions/0005-lifecycle-action-and-reporter-attribution.md); local mock+engine test 2026-12-31; deployed reporter provisioning and device selection remain **To verify**).
   - `categories.csv`: `name`/`label` pairs for the factory-configurable categories.
3. **Bump the form version** in `tools/build_odk_forms.py` (`FORM_VERSION`) for any change to the form definition or media lists, then regenerate the `.xlsx`/`.xml` artifacts. Keep the form ids stable. The current version is `2026123101`.
4. **Test on a non-production form/project first**, then publish with the private media attachments (see below). Never edit or delete raw submissions to fix a form problem; corrections are new linked submissions from the correction form.

Exact field, media, and policy details: [docs/odk-form-design.md](../../docs/odk-form-design.md).

## ODK Central upload and publish outline

These endpoints were executed against a **local self-hosted ODK Central instance** on **2026-12-31** (see [Live local ODK Central test (2026-12-31)](#live-local-odk-central-test-2026-12-31)); they were checked against central-backend source before that. The deployed Central version, request/response details beyond the paths listed, and built-in role names on the deployed version remain **To verify**.

| Step | Endpoint | Notes |
| --- | --- | --- |
| 1. Create/upload form | `POST /v1/projects/{projectId}/forms` | Body is the XForm XML or XLSX; optional `?publish=true`. For a draft-first flow, omit `?publish=true` so media can be attached first. |
| 2. Create/update draft | `POST /v1/projects/{projectId}/forms/{xmlFormId}/draft` | XForm XML or XLSX; use for form definition updates. |
| 3. List draft attachments | `GET /v1/projects/{projectId}/forms/{xmlFormId}/draft/attachments` | Confirm attachment names and state. |
| 4. Upload each media attachment | `POST /v1/projects/{projectId}/forms/{xmlFormId}/draft/attachments/{name}` | Raw CSV body; `{name}` must be `assets.csv`, `reporters.csv`, or `categories.csv`. |
| 5. Publish draft | `POST /v1/projects/{projectId}/forms/{xmlFormId}/draft/publish` | Publishes the draft form version with its attachments. |
| 6. Verify published attachments | `GET /v1/projects/{projectId}/forms/{xmlFormId}/attachments` | Confirm all three CSV attachments are present on the published form. |

- **Permissions:** the Central web user needs `form.create`, `form.update`, and `submission.read`. Locally (2026-12-31), upload/publish was performed by an admin web user and a dedicated web user granted the built-in project `viewer` role could read OData (`submission.read`); the exact built-in role names granting `form.create`/`form.update` and deployed-version permissions remain **To verify**.
- **All media required:** both forms reference the three CSV lists. Publish each form with all three media attachments (`assets.csv`, `reporters.csv`, `categories.csv`) present; a published form missing an attachment will fail to load in ODK Collect (**To verify** against deployed versions).
- **Same media set for both forms:** the main and correction forms both reference `assets.csv`, `reporters.csv`, and `categories.csv`; attach the same private per-factory media set to each published form.
- Upload and publish against a test project first; keep real per-factory media and form copies private.

## Live local ODK Central test (2026-12-31)

**Verified locally (2026-12-31, synthetic data, local self-hosted ODK Central only; not a deployed or device test):**

- Local ODK Central Docker Compose stack from `getodk/central` master commit `86631e1` (server submodule `e8e79703763fb06713b939f74fe010f51b39255f`), self-signed TLS on local-only ports 18080/18443, synthetic project `1`, admin web user created via the Central CLI, dedicated web user created via API and granted the built-in project `viewer` role.
- Both `factoryboy_breakdown` and `factoryboy_breakdown_correction` uploaded as drafts, all three synthetic CSV media files uploaded to draft attachments, drafts published, and published attachments confirmed (`exists: true`).
- Synthetic breakdown submission with a photo attachment accepted; the OData row exposed `__id = uuid:...`, `__system.formVersion = 2026123101`, top-level `asset_code`/`occurred_at` (`2026-12-31T04:00:36Z`), nested `asset_group`, and `__system.submissionDate`/`attachmentsPresent`. A synthetic correction submission was accepted on the separate correction form; the breakdown form's OData endpoint returned only the breakdown row and the correction form's OData endpoint returned only the correction row.
- The n8n forwarding workflow copy pointed at this local Central instance created one engine ticket on first run and replayed idempotently on rerun; see [integrations/n8n/README.md](../n8n/README.md#live-local-odk-central-test-2026-12-31).
- Not tested: ODK Collect device/offline behaviour, real per-factory media, deployed Central version, multi-row pagination (`@odata.nextLink`/`$skiptoken`), and correction ingestion/linking (not built).

## ODK Collect device test checklist

**To verify** — none of these have been run on a device; local Central API checks are recorded above. Record device model, Android version, ODK Collect version, and form version for each run.

- [ ] **Offline load:** both forms load with no connectivity and all three media lists are present.
- [ ] **QR scan:** scanning a valid asset QR label shows the matching asset confirmation. Confirm a QR-only submission is not blocked by the manual-selection constraint.
- [ ] **Manual fallback:** with QR empty or an invalid/unlisted QR, selecting an asset from the list is accepted and overrides the QR code.
- [ ] **Blank asset blocked:** no QR and no manual selection prevents submission.
- [ ] **Required fields:** missing reporter/category, blank or whitespace-only description, and missing photo are blocked with the configured messages.
- [ ] **Required photo:** capture is required (`appearance=new`; `max-pixels=1024` verified on device).
- [ ] **Future time rejection:** future `occurred_at` / `corrected_at` is blocked ("The time cannot be in the future.").
- [ ] **Correction flow:** the correction form requires original submission ID, reporter, correction reason, and correction time; corrected fields appear only for the selected `correction_fields`; corrected asset follows the same QR/manual rules; the separate correction form id is visible in Central.
- [ ] **Submit and sync:** offline capture for both forms syncs to ODK Central with form version and instance name as expected.
- [ ] **Duplicate sync / replay:** re-delivering the same submission through forwarding is handled idempotently by the engine (`odk:{submission_id}`), creating exactly one ticket.
- [ ] **Unknown asset lookup:** a code missing from the engine returns `404 not_found` from the QR lookup and follows the workflow failure/triage path without creating a ticket.
- [ ] **Privacy and access:** Central access is restricted to the correct factory/roles; test data is synthetic and contains no unnecessary personal data.
- [ ] **Shared device / low storage / clock skew:** multiple reporters, low storage/battery, and device clock behaviour are checked and recorded.

## Not yet done / To verify

- **Not deployed or published** to a production/deployed ODK Central instance; a local self-hosted Central instance was exercised on 2026-12-31 (see above) using temporary scripts outside the repository. The deployed Central version and production project setup remain **To verify**.
- **Not device-tested** on ODK Collect; all checklist items above are unrun.
- **Central compatibility To verify:** deployed ODK Central version, endpoint/query/body and attachment behaviour beyond the local test, publish semantics, attachment requirement for ODK Collect form loading, multi-row pagination, and exact built-in role names for `form.create`/`form.update` (upload/publish succeeded with an admin web user locally; `submission.read` worked with the built-in project `viewer` role).
- **Real media not yet used:** only synthetic placeholder CSVs exist here; replacement with real per-factory asset lists (`name` = engine `qr_code`), opaque reporter codes, and categories is **To verify** and must stay private.
- **Reporter-to-engine identity mapping** is implemented via the optional `reporter` ingest field and an admin-flagged ingest-service actor (ADR 0005) and verified locally on mock Central + live engine (2026-12-31); live reporter-code provisioning and deployed Central values remain **To verify**. **Exact RFC 3339 serialization/timezone handling** of `occurred_at` in forwarding: UTC `Z` verified locally on local Central (2026-12-31); other offsets and deployed versions remain **To verify**.
- **n8n forwarding workflow** is built and locally tested (2026-12-31; see [integrations/n8n/README.md](../n8n/README.md)): it resolves the effective `asset_code` via the engine QR lookup, forwards only the minimal ingestion body, and queries only the `factoryboy_breakdown` form so `factoryboy_breakdown_correction` submissions are not treated as new breakdowns. The local Central instance and n8n 3.7.7 were exercised together on 2026-12-31; deployed ODK Central and deployed n8n runtime remain **To verify**.
- **Correction ingestion/linking** in the engine/workflow is not built (**To verify**).
- English-only form text; factory-language localisation is **To verify**.

See [docs/odk-form-design.md](../../docs/odk-form-design.md#to-verify-register) for the consolidated register and [docs/architecture.md](../../docs/architecture.md#integration-verification-register) for integration-register items T1, T2, T6, and T22.
