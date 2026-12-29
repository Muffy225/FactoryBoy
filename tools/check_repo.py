#!/usr/bin/env python3
"""Read-only repository checks for FactoryBoy.

Usage: python tools/check_repo.py

Standard library only, offline, deterministic, and no file changes.
Exit code 0 means all checks passed; 1 means one or more failures.
"""

from __future__ import annotations

import json
import os
import re
import sys
from pathlib import Path
from urllib.parse import unquote

REPO_ROOT = Path(__file__).resolve().parent.parent

SKILL_FILES = (
    ".opencode/skills/factoryboy-domain/SKILL.md",
    ".opencode/skills/odk-form-design/SKILL.md",
    ".opencode/skills/automation-contracts/SKILL.md",
    ".opencode/skills/ai-triage-eval/SKILL.md",
)

REQUIRED_FILES = (
    "README.md",
    "AGENTS.md",
    "opencode.json",
    ".gitignore",
    ".gitattributes",
    ".editorconfig",
    ".env.example",
    "docs/README.md",
    "docs/mvp-scope.md",
    "docs/architecture.md",
    "docs/pilot-offer.md",
    "docs/runbook.md",
    "docs/decisions/0001-stack.md",
    "docs/decisions/0002-engine-service.md",
    ".opencode/README.md",
    *SKILL_FILES,
    "tools/README.md",
    "tools/check_repo.py",
    "templates/pilot-onboarding.md",
)

# Directories never descended into by the env-file check.
# "target" skips Cargo/Rust build outputs (for example engine/target/).
ENV_SCAN_SKIP_DIRS = {".git", "target"}

# Directories skipped by the limited secret scan (VCS, virtualenvs, caches, dependencies, Rust build outputs).
# "target" skips Cargo/Rust build outputs (for example engine/target/).
SECRET_SCAN_SKIP_DIRS = {
    ".git",
    "target",
    ".venv",
    "venv",
    "node_modules",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
}

BINARY_SUFFIXES = {
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".pdf",
    ".zip", ".gz", ".tgz", ".7z", ".sqlite", ".sqlite3", ".db",
    ".woff", ".woff2", ".ttf", ".otf", ".mp3", ".mp4", ".mov",
}

INLINE_LINK_RE = re.compile(
    r"!?\[(?:[^\[\]\\]|\\.)*\]\(\s*(<[^<>\n]*>|[^()\s]+)"
    r"(?:\s+(?:\"[^\"]*\"|'[^']*'|\([^()]*\)))?\s*\)"
)
SCHEME_RE = re.compile(r"^[A-Za-z][A-Za-z0-9+.\-]*:")
FENCE_RE = re.compile(r"^(`{3,}|~{3,})")

# Precise, high-signal patterns only. Each regex is written so this source file
# does not match its own patterns.
SECRET_PATTERNS = (
    (
        "private key block header",
        re.compile("-----BEGIN " + r"(?:[A-Z0-9 ]+ )?PRIVATE KEY-----"),
    ),
    ("AWS access key ID pattern", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("GitHub token pattern", re.compile(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b")),
    ("Slack token pattern", re.compile(r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b")),
    ("Google API key pattern", re.compile(r"\bAIza[0-9A-Za-z_\-]{35}\b")),
)

CheckResult = tuple[list[str], str]


def _rel_posix(root: Path, path: Path) -> str:
    return path.relative_to(root).as_posix()


def _iter_files(root: Path, suffix: str, skip_dirs: set[str]) -> list[Path]:
    """Return files under root with a matching suffix, sorted deterministically."""
    found: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(name for name in dirnames if name not in skip_dirs)
        for filename in sorted(filenames):
            if filename.lower().endswith(suffix):
                found.append(Path(dirpath) / filename)
    return sorted(found, key=lambda item: _rel_posix(root, item))


def check_required_files(root: Path) -> CheckResult:
    failures: list[str] = []
    for rel in REQUIRED_FILES:
        path = root / rel
        if not path.is_file():
            failures.append(f"{rel}: missing (expected a regular file)")
        elif path.stat().st_size == 0:
            failures.append(f"{rel}: file is empty")
    present = len(REQUIRED_FILES) - len(failures)
    return failures, f"{present}/{len(REQUIRED_FILES)} required files present and non-empty"


def check_opencode_json(root: Path) -> CheckResult:
    path = root / "opencode.json"
    if not path.is_file():
        return ["opencode.json: file missing"], "file missing"
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        return [f"opencode.json: cannot read ({exc.strerror or type(exc).__name__})"], "unreadable"
    except UnicodeDecodeError:
        return ["opencode.json: not valid UTF-8"], "invalid encoding"
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        return [
            f"opencode.json: invalid JSON at line {exc.lineno}, column {exc.colno}: {exc.msg}"
        ], "invalid JSON"
    if not isinstance(data, dict):
        return ["opencode.json: top-level value must be a JSON object"], "not a JSON object"
    failures: list[str] = []
    if "$schema" in data and (not isinstance(data["$schema"], str) or not data["$schema"].strip()):
        failures.append("opencode.json: '$schema' must be a non-empty string when present")
    return failures, "valid JSON object"


def parse_frontmatter(text: str) -> tuple[dict[str, str], str | None]:
    """Parse flat 'key: value' frontmatter between the first two '---' lines."""
    lines = text.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    if not lines or lines[0].strip() != "---":
        return {}, "frontmatter must start on the first line with '---'"
    closing = None
    for index in range(1, len(lines)):
        if lines[index].strip() == "---":
            closing = index
            break
    if closing is None:
        return {}, "frontmatter closing '---' not found"
    fields: dict[str, str] = {}
    for raw_line in lines[1:closing]:
        line = raw_line.strip()
        if not line or line.startswith("#") or ":" not in line:
            continue
        key, value = line.split(":", 1)
        key = key.strip()
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
            value = value[1:-1].strip()
        fields[key] = value
    return fields, None


def check_skill_frontmatter(root: Path) -> CheckResult:
    failures: list[str] = []
    valid = 0
    for rel in SKILL_FILES:
        path = root / rel
        if not path.is_file():
            failures.append(f"{rel}: skill file missing")
            continue
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
        except OSError as exc:
            failures.append(f"{rel}: cannot read ({exc.strerror or type(exc).__name__})")
            continue
        fields, error = parse_frontmatter(text)
        if error is not None:
            failures.append(f"{rel}: {error}")
            continue
        problems = [
            f"missing or empty '{key}'"
            for key in ("name", "description")
            if not fields.get(key)
        ]
        if problems:
            failures.append(f"{rel}: frontmatter " + "; ".join(problems))
        else:
            valid += 1
    return failures, f"{valid}/{len(SKILL_FILES)} skills have non-empty name and description"


def _strip_inline_code(line: str) -> str:
    """Replace inline code spans with spaces so examples are not parsed as links."""
    out: list[str] = []
    index = 0
    length = len(line)
    while index < length:
        if line[index] != "`":
            out.append(line[index])
            index += 1
            continue
        run_end = index
        while run_end < length and line[run_end] == "`":
            run_end += 1
        run = run_end - index
        closing = line.find("`" * run, run_end)
        while closing != -1:
            after = closing + run
            before_ok = closing == 0 or line[closing - 1] != "`"
            after_ok = after >= length or line[after] != "`"
            if before_ok and after_ok:
                break
            closing = line.find("`" * run, closing + 1)
        if closing == -1:
            out.append(line[index:run_end])
            index = run_end
        else:
            span_end = closing + run
            out.append(" " * (span_end - index))
            index = span_end
    return "".join(out)


def extract_markdown_links(text: str) -> list[tuple[int, str]]:
    """Return (line_number, raw_target) for inline Markdown links and images."""
    links: list[tuple[int, str]] = []
    fence_char = ""
    fence_len = 0
    for lineno, raw_line in enumerate(text.splitlines(), start=1):
        stripped = raw_line.lstrip()
        fence_match = FENCE_RE.match(stripped)
        if fence_char:
            if (
                fence_match
                and fence_match.group(1)[0] == fence_char
                and len(fence_match.group(1)) >= fence_len
                and stripped[len(fence_match.group(1)):].strip() == ""
            ):
                fence_char = ""
            continue
        if fence_match:
            fence_char = fence_match.group(1)[0]
            fence_len = len(fence_match.group(1))
            continue
        line = _strip_inline_code(raw_line)
        for match in INLINE_LINK_RE.finditer(line):
            target = match.group(1).strip()
            if target.startswith("<") and target.endswith(">"):
                target = target[1:-1].strip()
            links.append((lineno, target))
    return links


def _local_link_path(raw_target: str) -> str | None:
    """Return a decoded local path, or None for links that are not local files."""
    target = raw_target.strip()
    if not target or target.startswith("#") or target.startswith("//"):
        return None
    if SCHEME_RE.match(target):
        return None
    target = target.split("#", 1)[0].split("?", 1)[0]
    if not target:
        return None
    return unquote(target)


def _candidate_path(root: Path, md_file: Path, target: str) -> Path | None:
    """Normalize a link target to a path inside root, or None if it escapes root."""
    if target.startswith("/"):
        base = root
        relative = target.lstrip("/")
    else:
        base = md_file.parent
        relative = target
    parts = [part for part in relative.split("/") if part not in ("", ".")]
    candidate = Path(os.path.normpath(str(base.joinpath(*parts))))
    root_norm = os.path.normpath(str(root))
    try:
        common = os.path.commonpath([root_norm, str(candidate)])
    except ValueError:
        return None
    if os.path.normcase(common) != os.path.normcase(root_norm):
        return None
    return candidate


def _exists_exact_case(root: Path, candidate: Path) -> bool:
    """Check existence segment by segment so case mismatches fail on any OS."""
    try:
        relative = os.path.relpath(str(candidate), str(root))
    except ValueError:
        return False
    if relative == ".":
        return root.is_dir()
    current = root
    for part in Path(relative).parts:
        if part == "..":
            return False
        try:
            names = {entry.name for entry in current.iterdir()}
        except OSError:
            return False
        if part not in names:
            return False
        current = current / part
    return current.exists()


def check_markdown_links(root: Path) -> CheckResult:
    failures: list[str] = []
    md_files = _iter_files(root, ".md", {".git"})
    links_checked = 0
    for md_file in md_files:
        rel_md = _rel_posix(root, md_file)
        try:
            text = md_file.read_text(encoding="utf-8", errors="replace")
        except OSError as exc:
            failures.append(f"{rel_md}: cannot read ({exc.strerror or type(exc).__name__})")
            continue
        for lineno, raw_target in extract_markdown_links(text):
            target = _local_link_path(raw_target)
            if target is None:
                continue
            links_checked += 1
            candidate = _candidate_path(root, md_file, target)
            if candidate is None:
                failures.append(
                    f"{rel_md}:{lineno}: local link '{raw_target}' points outside the repository"
                )
            elif not _exists_exact_case(root, candidate):
                failures.append(f"{rel_md}:{lineno}: broken local link '{raw_target}'")
    summary = f"{links_checked} local link(s) checked in {len(md_files)} Markdown file(s)"
    return failures, summary


def check_env_files(root: Path) -> CheckResult:
    failures: list[str] = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(name for name in dirnames if name not in ENV_SCAN_SKIP_DIRS)
        for filename in sorted(filenames):
            is_env = filename == ".env" or filename.startswith(".env.")
            if is_env and filename != ".env.example":
                rel = _rel_posix(root, Path(dirpath) / filename)
                failures.append(f"{rel}: environment file found (only .env.example may be tracked)")
    if failures:
        return failures, f"{len(failures)} forbidden .env file(s) found"
    return failures, "no .env files other than .env.example"


def check_secret_patterns(root: Path) -> CheckResult:
    failures: list[str] = []
    scanned = 0
    for path in _iter_files(root, "", SECRET_SCAN_SKIP_DIRS):
        if path.suffix.lower() in BINARY_SUFFIXES:
            continue
        rel = _rel_posix(root, path)
        try:
            data = path.read_bytes()
        except OSError as exc:
            failures.append(f"{rel}: cannot read ({exc.strerror or type(exc).__name__})")
            continue
        if b"\x00" in data:
            continue
        scanned += 1
        text = data.decode("utf-8", errors="replace")
        for label, pattern in SECRET_PATTERNS:
            for match in pattern.finditer(text):
                lineno = text.count("\n", 0, match.start()) + 1
                failures.append(
                    f"{rel}:{lineno}: matches limited {label}; "
                    "remove it and rotate the credential if real"
                )
    return failures, f"{scanned} text file(s) scanned"


CHECKS = (
    ("required files", check_required_files),
    ("opencode.json", check_opencode_json),
    ("skill frontmatter", check_skill_frontmatter),
    ("markdown links", check_markdown_links),
    ("env hygiene", check_env_files),
    ("accidental-secret scan", check_secret_patterns),
)


def main() -> int:
    root = REPO_ROOT
    print("FactoryBoy repository check")
    total_failures = 0
    for label, check in CHECKS:
        failures, summary = check(root)
        print(f"{'PASS' if not failures else 'FAIL'}  {label}: {summary}")
        for failure in failures:
            print(f"      - {failure}")
        total_failures += len(failures)
    if total_failures:
        print(f"Result: FAIL ({total_failures} problem(s) found)")
        return 1
    print("Result: PASS (all checks passed)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
