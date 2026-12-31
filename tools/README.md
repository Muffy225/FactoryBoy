# Repository Tooling

This directory holds the repository's local checks and build tools. The engine service vertical slice is implemented separately as a local synthetic-data prototype (see [ADR 0002](../docs/decisions/0002-engine-service.md) and the root README's [Local verification record](../README.md#local-verification-record-2026-12-29)); these checks do not build or run it.

## Repository check

Run from the repository root (or any other working directory — the script resolves the repository root from its own location):

```text
python tools/check_repo.py
```

- **Requirements:** Python 3.9 or newer (tested on Python 3.14.6), standard library only. No install step and no network access.
- **Behaviour:** offline, read-only, and deterministic; it makes no file changes. It exits `0` when every check passes and `1` on any failure, printing a concise pass/fail report with repo-relative paths only.

### What it checks

1. **Required files:** every expected file exists as a non-empty regular file (15 in total) — [README.md](../README.md), `.gitignore`, `.gitattributes`, `.editorconfig`, `.env.example`, the seven docs under `docs/` (`README.md`, `mvp-scope.md`, `architecture.md`, `pilot-offer.md`, `runbook.md`, `decisions/0001-stack.md`, `decisions/0002-engine-service.md`, indexed in [docs/README.md](../docs/README.md)), this README, `tools/check_repo.py`, and `templates/pilot-onboarding.md`.
2. **Local Markdown links and images:** scans every `.md` file outside `.git` for inline links and images (`[text](target)` and `![alt](target)`). It ignores fenced code blocks, inline code spans, empty targets, pure anchors, and any target with a URL scheme (`http`, `https`, `mailto`, `tel`, `data`, and similar). For local targets it strips `#fragment` and `?query`, percent-decodes, resolves relative to the containing file (or the repository root for a leading `/`), and checks that the target exists inside the repository with matching letter case.
3. **Env files:** no file named `.env` or `.env.*` exists anywhere outside `.git`, except `.env.example`.
4. **Limited accidental-secret scan:** scans text files outside `.git`, `target` (Rust/Cargo build outputs), and common cache, virtualenv, and dependency directories against a few high-signal patterns only:
   - private key block headers;
   - AWS access key IDs (`AKIA` followed by 16 uppercase letters or digits);
   - GitHub tokens (`gh` plus `p`, `o`, `u`, `s`, or `r`, underscore, then 20+ alphanumerics);
   - Slack tokens (`xox` plus `b`, `a`, `p`, `r`, or `s`, hyphen, then 10+ token characters);
   - Google API keys (`AIza` followed by 35 key characters).

   Findings report the repo-relative path and line number only, never the matched value.

### Limitations

- **Not a security scanner.** The secret check is a best-effort accidental-leak tripwire for five patterns only. It does not detect encoded, split, truncated, or other credential formats, and a pass is not a security or compliance assurance. Review diffs before committing.
- **Not a link crawler.** External URLs are never fetched or validated; `#anchors` are not checked; reference-style Markdown links (`[id]: target`) and raw HTML links are not parsed; symlinks are followed only as ordinary filesystem entries by the existence check.
- **Not a content validator.** It does not check prose, factual accuracy, ticket terminology, ADR status, or whether configuration values are sensible.
- **Scope of the file scan:** the secret scan skips binary files and common ignored/vendor/build directories (`.git`, `target` for Cargo/Rust build outputs, virtualenvs, `node_modules`, Python caches). The env-file check skips `.git` and `target`.
- **Required-file list is fixed in the script:** adding a new required doc means updating `REQUIRED_FILES` in `tools/check_repo.py`.
- **Local-only files skipped:** git-ignored coding-agent files (`AGENTS.md`, `opencode.json`, `.opencode/`) are excluded from the link and secret scans, so results match a fresh clone.

## ODK form build

Run from the repository root:

```text
python tools/build_odk_forms.py
python tools/build_odk_forms.py --validate
python tools/build_odk_forms.py --validate --odk-validate-jar PATH
python tools/build_odk_forms.py --out-dir PATH
python tools/build_odk_forms.py --force
```

- **Requirements:** Python 3.9+ (verified locally on Python 3.14.6); `openpyxl` (3.1.5 verified) and `pyxform` (5.0.0 verified) for building. For `--validate`: Java on `PATH` plus the ODK Validate jar (located inside the installed pyxform package by default, overridable with `--odk-validate-jar PATH`).
- **Behaviour:** writes `factoryboy_breakdown.xlsx/.xml`, `factoryboy_breakdown_correction.xlsx/.xml`, and writes `media/{assets,reporters,categories}.csv` under `integrations/odk/` (or `--out-dir PATH`) only when missing; existing `media/*.csv` files are kept unless `--force` is given, so private per-factory lists are not overwritten. The build is deterministic (fixed workbook metadata and zip entry timestamps, LF line endings, final newline). It converts with pyxform `validate=False` and runs `java -Djava.awt.headless=true -jar <jar> <xml>` directly, because pyxform's `validate=True` fails on this Windows setup. It fails on pyxform warnings, validator failures, or missing dependencies. No network access; synthetic placeholder media only (real per-factory lists stay private).
- **Verified locally (2026-12-31):** `python tools/build_odk_forms.py --validate` exited `0`; no pyxform warnings; both forms printed `>> Xform is valid!`; repeat builds were byte-identical.
- **Limitations:** offline artifact validation only; not device-tested and not deployed to a production ODK Central instance (the forms were uploaded, published with media, and exercised on a local self-hosted ODK Central instance on 2026-12-31; see [integrations/odk/README.md](../integrations/odk/README.md#live-local-odk-central-test-2026-12-31)). Details are in [integrations/odk/README.md](../integrations/odk/README.md) and [docs/odk-form-design.md](../docs/odk-form-design.md).

## n8n notification dispatcher drill

Run from the repository root against the running local Compose stack:

```text
python tools/n8n_dispatch_drill.py
python tools/n8n_dispatch_drill.py --keep-temp
```

- **Requirements:** Python 3.9+ (standard library only), Docker daemon, the `n8nio/n8n:3.7.7` Docker image available locally (pull it first; the drill never pulls), and the local Compose stack healthy at `http://127.0.0.1:8080` (override with `FB_BASE_URL`; `FB_BOOTSTRAP_TOKEN` defaults to the local Compose value). Exits `0` on PASS and `1` on any failure.
- **Behaviour:** seeds synthetic engine data (tenant, factory, asset, operator member/token, three `ticket.new` recipients), creates one ticket so three outbox rows enqueue, and starts a loopback stdlib stub that imitates the WhatsApp Cloud API messages endpoint (200 for one recipient, 500 for the second, 400 for the third; validates bearer token, path, and template payload shape). It builds a private temporary CLI copy of `integrations/n8n/factoryboy-notification-dispatcher.json` (Schedule Trigger swapped for Execute Workflow Trigger; synthetic CONFIG/credentials), initializes a temporary n8n data directory, imports the workflow and credentials with n8n 3.7.7, and executes it. It verifies the execution summary, provider requests, and engine outbox states (`sent`, `retry_scheduled`, `failed_permanent`, attempt counts, sanitized errors, 60-second retry backoff), then reruns immediately (no claimable rows: zero provider calls, no state change) and runs an unedited placeholder copy (fails at **Build Config** before any HTTP request).
- **Verified locally (2026-12-31):** PASS with 40 checks against the local synthetic-data stack on 2026-12-31. See [integrations/n8n/README.md](../integrations/n8n/README.md#dispatcher-local-verification-2026-12-31) for the check table and To-verify register.
- **Limitations:** synthetic local test only; it does not call Meta's real WhatsApp Cloud API and does not validate template approval, opt-in, provider rates, or delivery receipts. It uses a private temporary directory and removes it on success (`--keep-temp` keeps it for debugging); never point it at shared or non-local data.

## Indexing and search notes

- For now, use Git and a `.gitignore`-aware `rg` (ripgrep) for text search. Engine source files live under `engine/` (Rust workspace, C++ transition module, SQL migration, and end-to-end tests); they are not required by this checker.
- Start from the entry points: [README.md](../README.md) and [docs/README.md](../docs/README.md) (documentation index).
- Do not add a heavy code indexer or semantic search tool yet. Revisit when real source code or content volume makes direct reading and `rg` insufficient.

## Backup and restore drill

Run from the repository root against the running local Compose stack:

```text
python tools/backup_drill.py                # backup + restore drill + verification
python tools/backup_drill.py --backup-only  # write a dump without restoring
```

- **Requirements:** Python 3.9+ (standard library only), Docker with the local Compose stack up, and the `postgres:17-alpine` image available locally (the drill never pulls). Exits `0` on PASS and `1` on any failure.
- **Behaviour:** dumps the engine database with `pg_dump` into `backups/` (git-ignored; synthetic data only — never point it at a database with real customer data), restores the dump into a disposable name-pinned scratch container (`factoryboy-restore-drill`, no host port, force-removed even on failure), and verifies the restored copy against the source: row counts for every table including `_sqlx_migrations`, table/index/trigger/CHECK-constraint counts, `event_ledger` and ticket-state fingerprints, the append-only ledger trigger, and a cycle timestamp CHECK constraint. The running stack is never written to.
- **Verified locally (2026-12-30):** PASS with 30 checks covering all 16 engine tables (including the four notification/escalation configuration tables added by migration `202612300004`), schema-object counts, fingerprints, and constraint proofs. The drill is recorded in the root README's [Local verification record](../README.md#local-verification-record-2026-12-29) and the [runbook](../docs/runbook.md#backup-export-and-restore). Scratch readiness probes the container's final PostgreSQL server over TCP (two consecutive successes), avoiding a race with the image's temporary init server. Production backup encryption, schedule, retention, and a target-deployment restore test remain **To verify**.
- **Limitations:** local synthetic-data rehearsal only; it does not back up MongoDB (rebuildable from PostgreSQL), Baserow, ODK Central, or n8n, and it does not test encrypted/offsite storage.
