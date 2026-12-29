# OpenCode Project Setup

This directory holds FactoryBoy's project-level OpenCode configuration guidance and skills. It is guidance only: the pilot product and integrations remain proposed, while a local synthetic-data engine vertical slice is implemented and verified locally (see the [Local verification record](../README.md#local-verification-record-2026-12-29)). Nothing described here is a claim about a deployed pilot or production software.

## Instruction sources

- [AGENTS.md](../AGENTS.md) — working agreement, source-of-truth precedence, and guardrails. OpenCode auto-discovers `AGENTS.md` at the repository root.
- [docs/README.md](../docs/README.md) — documentation index. It is listed in the `instructions` array of [opencode.json](../opencode.json).
- [README.md](../README.md) — product summary and canonical glossary.
- [tools/README.md](../tools/README.md) — repository check command, what it covers, and search notes.

If guidance here conflicts with [AGENTS.md](../AGENTS.md) or the docs it points to, follow the precedence order in AGENTS.md and report the conflict.

## How project skills are discovered

OpenCode discovers a project skill from this path:

```text
.opencode/skills/<skill-id>/SKILL.md
```

Each `SKILL.md` starts with YAML frontmatter containing a non-empty `name` and `description`. The description states when the agent should load the skill. Supporting files (templates, checklists, examples) stay inside that skill's own directory.

These skills are project-specific working aids for the proposed pilot and local engine slice. They do not add tools, APIs, or integrations, and they do not override the canonical docs.

## Local skills

| Skill | Load when | File |
| --- | --- | --- |
| `factoryboy-domain` | Writing or reviewing FactoryBoy docs, ticket states, roles, evidence rules, metrics, or scope for the Indian SMB factory maintenance registry. | [SKILL.md](skills/factoryboy-domain/SKILL.md) |
| `odk-form-design` | Designing, reviewing, or testing the offline ODK Collect breakdown form, QR asset capture, evidence rules, corrections, or form versioning. | [SKILL.md](skills/odk-form-design/SKILL.md) |
| `automation-contracts` | Designing or reviewing the event envelope, dedupe and event ledger, outbox and retries, escalation rule, or replay/out-of-order tests across the Rust API/PostgreSQL engine slice and the proposed ODK Central, Baserow, n8n, and WhatsApp integrations. | [SKILL.md](skills/automation-contracts/SKILL.md) |
| `ai-triage-eval` | Discussing or planning the deferred, default-off local Ollama triage: data boundary, golden set, metrics, gates, logging, and rollback. | [SKILL.md](skills/ai-triage-eval/SKILL.md) |

## Adding or changing a skill

1. Create or edit `.opencode/skills/<skill-id>/SKILL.md`.
2. Start the file with frontmatter containing non-empty `name` and `description` values. Keep the description specific about when to load the skill.
3. Write concise, project-specific workflow and checklist content. Link to the canonical docs with relative paths (from a skill directory, the repository root is `../../../`) instead of copying definitions.
4. Keep any supporting files inside that skill's directory. Never add secrets, real customer data, or filled-in onboarding checklists.
5. Add the skill to the table above and to `SKILL_FILES` in [tools/check_repo.py](../tools/check_repo.py).
6. Run `python tools/check_repo.py` and confirm all checks pass.
