# Repository Tooling

This directory holds the repository's local checks. The engine service vertical slice is implemented separately as a local synthetic-data prototype (see [ADR 0002](../docs/decisions/0002-engine-service.md) and the root README's [Local verification record](../README.md#local-verification-record-2026-12-29)); these checks do not build or run it.

## Repository check

Run from the repository root (or any other working directory — the script resolves the repository root from its own location):

```text
python tools/check_repo.py
```

- **Requirements:** Python 3.9 or newer (tested on Python 3.14.6), standard library only. No install step and no network access.
- **Behaviour:** offline, read-only, and deterministic; it makes no file changes. It exits `0` when every check passes and `1` on any failure, printing a concise pass/fail report with repo-relative paths only.

### What it checks

1. **Required files:** every expected file exists as a non-empty regular file (22 in total) — [README.md](../README.md), [AGENTS.md](../AGENTS.md), `opencode.json`, `.gitignore`, `.gitattributes`, `.editorconfig`, `.env.example`, the seven docs under `docs/` (`README.md`, `mvp-scope.md`, `architecture.md`, `pilot-offer.md`, `runbook.md`, `decisions/0001-stack.md`, `decisions/0002-engine-service.md`, indexed in [docs/README.md](../docs/README.md)), [.opencode/README.md](../.opencode/README.md), the four skill files under `.opencode/skills/`, this README, `tools/check_repo.py`, and `templates/pilot-onboarding.md`.
2. **`opencode.json`:** parses as JSON, is a top-level object, and has a non-empty string `$schema` if the field is present. It does not validate OpenCode options beyond that.
3. **Skill frontmatter:** each of the four `.opencode/skills/<skill-id>/SKILL.md` files starts with `---` frontmatter containing non-empty `name` and `description`. The parser handles CRLF and strips optional surrounding quotes on flat `key: value` lines. It is not a full YAML parser.
4. **Local Markdown links and images:** scans every `.md` file outside `.git` for inline links and images (`[text](target)` and `![alt](target)`). It ignores fenced code blocks, inline code spans, empty targets, pure anchors, and any target with a URL scheme (`http`, `https`, `mailto`, `tel`, `data`, and similar). For local targets it strips `#fragment` and `?query`, percent-decodes, resolves relative to the containing file (or the repository root for a leading `/`), and checks that the target exists inside the repository with matching letter case.
5. **Env files:** no file named `.env` or `.env.*` exists anywhere outside `.git`, except `.env.example`.
6. **Limited accidental-secret scan:** scans text files outside `.git`, `target` (Rust/Cargo build outputs), and common cache, virtualenv, and dependency directories against a few high-signal patterns only:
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
- **Frontmatter scope:** only presence of non-empty `name` and `description` is checked. Nested YAML, lists, and multi-line values are not interpreted.
- **Scope of the file scan:** the secret scan skips binary files and common ignored/vendor/build directories (`.git`, `target` for Cargo/Rust build outputs, virtualenvs, `node_modules`, Python caches). The env-file check skips `.git` and `target`.
- **Required-file list is fixed in the script:** adding a new required doc or skill means updating `REQUIRED_FILES` (and `SKILL_FILES` for skills) in `tools/check_repo.py`.

## Indexing and search notes

- For now, use Git and a `.gitignore`-aware `rg` (ripgrep) for text search. Engine source files live under `engine/` (Rust workspace, C++ transition module, SQL migration, and end-to-end tests); they are not required by this checker.
- Start from the entry points: [AGENTS.md](../AGENTS.md) (working agreement and read order), [docs/README.md](../docs/README.md) (documentation index), [.opencode/README.md](../.opencode/README.md) (skills and instruction sources), and this README.
- Do not add a heavy code indexer or semantic search tool yet. Revisit when real source code or content volume makes direct reading and `rg` insufficient.
