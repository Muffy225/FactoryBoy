#!/usr/bin/env python3
"""Local backup and restore drill for the FactoryBoy engine database.

Run from the repository root against the local Compose stack:

    python tools/backup_drill.py              # backup + restore drill + verify
    python tools/backup_drill.py --backup-only

What the full drill does, in order:

1. Dumps the running PostgreSQL engine database with pg_dump into
   ``backups/`` (git-ignored; synthetic data only — never point this at a
   database holding real customer data).
2. Starts a disposable ``postgres:17-alpine`` scratch container (no host
   port, removed afterwards) and restores the dump into it. The running
   stack is never written to.
3. Verifies the restored copy against the source: per-table row counts,
   table/index/trigger/CHECK-constraint counts, event-ledger and
   ticket-state fingerprints, the append-only ledger trigger, and a cycle
   timestamp CHECK constraint.
4. Removes the scratch container and reports PASS/FAIL.

Requirements: Python 3.9+ (standard library only), Docker with the local
Compose stack running. Exits 0 on PASS, 1 on any failure.
"""

from __future__ import annotations

import os
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DB_USER = "factoryboy"
DB_NAME = "factoryboy"
STACK_SERVICE = "postgres"
SCRATCH_NAME = "factoryboy-restore-drill"
IMAGE = "postgres:17-alpine"
BACKUP_DIR = ROOT / "backups"
READY_TIMEOUT_SECONDS = 60.0
READY_INTERVAL_SECONDS = 1.0

# Every table in the engine schema, including the migration bookkeeping.
TABLES = (
    "tenants",
    "factories",
    "assets",
    "tickets",
    "ticket_cycles",
    "event_ledger",
    "projection_outbox",
    "notification_outbox",
    "notification_recipients",
    "escalation_firings",
    "escalation_settings",
    "business_hours",
    "factory_holidays",
    "pm_items",
    "owner_summary_schedules",
    "owner_summary_deliveries",
    "actors",
    "actor_tokens",
    "factory_memberships",
    "_sqlx_migrations",
)

PASSED = 0


def ok(condition: bool, message: str) -> bool:
    if not condition:
        raise AssertionError(message)
    global PASSED
    PASSED += 1
    print(f"PASS  {message}", flush=True)
    return True


def run(
    args: list[str],
    *,
    cwd: Path | None = None,
    stdin_file: Path | None = None,
    timeout: float = 300.0,
) -> subprocess.CompletedProcess:
    stdin = open(stdin_file, "rb") if stdin_file is not None else subprocess.DEVNULL
    try:
        return subprocess.run(
            args,
            cwd=str(cwd) if cwd else None,
            stdin=stdin,
            capture_output=True,
            timeout=timeout,
        )
    finally:
        if stdin_file is not None:
            stdin.close()


def stack_psql(sql: str) -> str:
    proc = run(
        [
            "docker",
            "compose",
            "exec",
            "-T",
            STACK_SERVICE,
            "psql",
            "-U",
            DB_USER,
            "-d",
            DB_NAME,
            "-v",
            "ON_ERROR_STOP=1",
            "-t",
            "-A",
            "-c",
            sql,
        ],
        cwd=ROOT,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"source psql failed ({proc.returncode}): "
            f"{proc.stderr.decode(errors='replace').strip()[:400]}\nSQL: {sql}"
        )
    return proc.stdout.decode(errors="replace").strip()


def scratch_psql(sql: str) -> str:
    proc = run(
        [
            "docker",
            "exec",
            SCRATCH_NAME,
            "psql",
            "-U",
            DB_USER,
            "-d",
            DB_NAME,
            "-v",
            "ON_ERROR_STOP=1",
            "-t",
            "-A",
            "-c",
            sql,
        ],
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"restored psql failed ({proc.returncode}): "
            f"{proc.stderr.decode(errors='replace').strip()[:400]}\nSQL: {sql}"
        )
    return proc.stdout.decode(errors="replace").strip()


def expect_scratch_error(sql: str, marker: str, label: str) -> None:
    proc = run(
        [
            "docker",
            "exec",
            SCRATCH_NAME,
            "psql",
            "-U",
            DB_USER,
            "-d",
            DB_NAME,
            "-v",
            "ON_ERROR_STOP=1",
            "-t",
            "-A",
            "-c",
            sql,
        ],
    )
    stderr = proc.stderr.decode(errors="replace")
    ok(
        proc.returncode != 0 and marker in stderr,
        f"{label} rejected on the restored copy",
    )


def remove_scratch() -> None:
    run(["docker", "rm", "-f", SCRATCH_NAME], timeout=60.0)


def dump_database(dump_path: Path) -> None:
    BACKUP_DIR.mkdir(parents=True, exist_ok=True)
    proc = run(
        [
            "docker",
            "compose",
            "exec",
            "-T",
            STACK_SERVICE,
            "pg_dump",
            "-U",
            DB_USER,
            "-d",
            DB_NAME,
        ],
        cwd=ROOT,
        timeout=600.0,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            "pg_dump failed "
            f"({proc.returncode}): {proc.stderr.decode(errors='replace').strip()[:400]}"
        )
    dump_path.write_bytes(proc.stdout)
    size = dump_path.stat().st_size
    ok(size > 0, f"pg_dump wrote a non-empty dump ({size:,} bytes) to {dump_path.relative_to(ROOT)}")


def wait_scratch_ready() -> None:
    """Wait until the scratch PostgreSQL's *final* server accepts TCP
    connections. The image entrypoint first starts a temporary init server
    that listens only on the unix socket, so a socket-based ``pg_isready``
    can report ready during initialization and then watch the socket vanish
    when the temporary server shuts down so the real one can start (observed
    as ``the database system is shutting down`` or a missing socket). The
    temporary server never listens on TCP, so ``-h 127.0.0.1`` only answers
    once the final server is up; two consecutive successes guard against any
    other restart edge.
    """
    deadline = time.time() + READY_TIMEOUT_SECONDS
    consecutive = 0
    while time.time() < deadline:
        proc = run(
            [
                "docker",
                "exec",
                SCRATCH_NAME,
                "pg_isready",
                "-h",
                "127.0.0.1",
                "-U",
                DB_USER,
                "-d",
                DB_NAME,
            ],
            timeout=30.0,
        )
        if proc.returncode == 0:
            consecutive += 1
            if consecutive >= 2:
                ok(True, "scratch PostgreSQL is ready (final server, TCP probe)")
                return
        else:
            consecutive = 0
        time.sleep(READY_INTERVAL_SECONDS)
    raise AssertionError(
        f"scratch container was not ready within {READY_TIMEOUT_SECONDS:.0f}s"
    )


def start_scratch() -> None:
    remove_scratch()
    proc = run(
        [
            "docker",
            "run",
            "-d",
            "--pull",
            "never",
            "--name",
            SCRATCH_NAME,
            "-e",
            f"POSTGRES_USER={DB_USER}",
            "-e",
            f"POSTGRES_DB={DB_NAME}",
            "-e",
            "POSTGRES_HOST_AUTH_METHOD=trust",
            IMAGE,
        ],
        timeout=120.0,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            "failed to start the scratch container (is the postgres:17-alpine image "
            f"available locally?): {proc.stderr.decode(errors='replace').strip()[:400]}"
        )
    ok(True, f"scratch container {SCRATCH_NAME} started (no host port, disposable)")


def restore_dump(dump_path: Path) -> None:
    proc = run(
        [
            "docker",
            "exec",
            "-i",
            SCRATCH_NAME,
            "psql",
            "-U",
            DB_USER,
            "-d",
            DB_NAME,
            "-v",
            "ON_ERROR_STOP=1",
            "-q",
            "-f",
            "-",
        ],
        stdin_file=dump_path,
        timeout=600.0,
    )
    stderr = proc.stderr.decode(errors="replace").strip()
    if proc.returncode != 0:
        raise RuntimeError(
            f"restore failed ({proc.returncode}): {stderr[:600]}"
        )
    ok(True, "dump restored into the scratch container with ON_ERROR_STOP")


def verify() -> None:
    # Row counts for every table.
    for table in TABLES:
        source = stack_psql(f"SELECT count(*) FROM {table}")
        restored = scratch_psql(f"SELECT count(*) FROM {table}")
        ok(
            source == restored and source != "",
            f"table {table}: {source} rows match the restored copy",
        )

    # Schema objects.
    for label, sql in (
        (
            "tables",
            "SELECT count(*) FROM pg_tables WHERE schemaname = 'public'",
        ),
        (
            "indexes",
            "SELECT count(*) FROM pg_indexes WHERE schemaname = 'public'",
        ),
        (
            "triggers",
            "SELECT count(*) FROM pg_trigger WHERE NOT tgisinternal",
        ),
        (
            "CHECK constraints",
            "SELECT count(*) FROM pg_constraint WHERE contype = 'c'",
        ),
    ):
        source = stack_psql(sql)
        restored = scratch_psql(sql)
        ok(
            source == restored and source != "",
            f"schema {label}: {source} match the restored copy",
        )

    # Data fingerprints (ordering-independent concatenations hashed with md5).
    fingerprints = (
        (
            "event_ledger event IDs",
            "SELECT md5(coalesce(string_agg(event_id, ',' ORDER BY event_id), '')) "
            "FROM event_ledger",
        ),
        (
            "ticket state",
            "SELECT md5(coalesce(string_agg("
            "id::text || '|' || status || '|' || cycle_no::text || '|' || version::text, "
            "',' ORDER BY id), '')) FROM tickets",
        ),
    )
    for label, sql in fingerprints:
        source = stack_psql(sql)
        restored = scratch_psql(sql)
        ok(
            source == restored and source != "",
            f"fingerprint {label} matches the restored copy",
        )

    # Append-only ledger trigger still fires on the restored copy.
    ledger_rows = scratch_psql("SELECT count(*) FROM event_ledger")
    if ledger_rows != "0":
        expect_scratch_error(
            "UPDATE event_ledger SET actor_id = 'drill' "
            "WHERE event_id = (SELECT event_id FROM event_ledger LIMIT 1)",
            "append-only",
            "append-only ledger trigger",
        )
    else:
        print("SKIP  append-only trigger proof (no ledger rows in this dump)", flush=True)

    # Cycle timestamp CHECK constraint still fires on the restored copy.
    cycle_rows = scratch_psql("SELECT count(*) FROM ticket_cycles")
    if cycle_rows != "0":
        expect_scratch_error(
            "UPDATE ticket_cycles SET acknowledged_at = opened_at - interval '1 second' "
            "WHERE ctid = (SELECT ctid FROM ticket_cycles LIMIT 1)",
            "ticket_cycles_ack_after_open",
            "cycle timestamp CHECK constraint",
        )
    else:
        print("SKIP  cycle CHECK proof (no ticket cycles in this dump)", flush=True)


def main() -> int:
    global PASSED
    backup_only = "--backup-only" in sys.argv[1:]
    unexpected = [arg for arg in sys.argv[1:] if arg != "--backup-only"]
    if unexpected:
        print(f"FAIL unknown arguments: {' '.join(unexpected)}", file=sys.stderr)
        return 1

    stamp = datetime.now(timezone.utc).strftime("%Y%m%d-%H%M%S")
    dump_path = BACKUP_DIR / f"factoryboy-{stamp}.sql"

    print("FactoryBoy backup/restore drill", flush=True)
    try:
        # Pre-flight: the local stack must be up (read-only check).
        ready = run(
            [
                "docker",
                "compose",
                "exec",
                "-T",
                STACK_SERVICE,
                "pg_isready",
                "-U",
                DB_USER,
                "-d",
                DB_NAME,
            ],
            cwd=ROOT,
            timeout=60.0,
        )
        if ready.returncode != 0:
            raise AssertionError(
                "the local Compose stack is not reachable; start it with "
                "`docker compose up -d --build --wait` first"
            )
        ok(True, "source stack is reachable (read-only pre-flight)")

        dump_database(dump_path)
        if backup_only:
            print(
                f"Result: PASS (backup only; {PASSED} checks) — {dump_path}",
                flush=True,
            )
            return 0

        start_scratch()
        try:
            wait_scratch_ready()
            restore_dump(dump_path)
            verify()
        finally:
            remove_scratch()
            print(f"PASS  scratch container {SCRATCH_NAME} removed", flush=True)
            PASSED += 1
    except Exception as exc:
        try:
            remove_scratch()
        except Exception:
            pass
        print(f"FAIL: {PASSED} checks passed before failure: {exc}", flush=True)
        return 1

    print(
        f"Result: PASS (backup/restore drill; {PASSED} checks) — dump kept at "
        f"{dump_path.relative_to(ROOT)} (git-ignored, synthetic data only)",
        flush=True,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
