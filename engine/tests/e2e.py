#!/usr/bin/env python3
"""Stdlib-only end-to-end checks for the FactoryBoy engine vertical slice.

Run from the repository root against the local Compose stack:
    python engine/tests/e2e.py

Override the base URL with FB_BASE_URL (default http://127.0.0.1:8080).
The script uses only synthetic, uniquely generated IDs and values.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import threading
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request
import uuid
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BASE_URL = os.environ.get("FB_BASE_URL", "http://127.0.0.1:8080").rstrip("/")
RATE_LIMIT = int(os.environ.get("FB_RATE_LIMIT_PER_MINUTE", "120"))
BOOTSTRAP_TOKEN = os.environ.get("FB_BOOTSTRAP_TOKEN", "factoryboy-local-bootstrap")
ADMIN_ACTOR_ID = "e2e-admin"
BODY_TIMEOUT = 20.0
OMIT = object()
NO_AUTH = object()
VALID_ROLES = ("operator_reporter", "supervisor_technician", "owner_manager")

AUTH_LOCK = threading.RLock()
AUTH_STATE = {"admin_token": None, "tokens": {}, "memberships": set()}


class HttpResponse:
    def __init__(self, status: int, headers: dict, raw: bytes) -> None:
        self.status = status
        self.headers = headers
        self.raw = raw
        try:
            self.json = json.loads(raw.decode("utf-8")) if raw else None
        except Exception:
            self.json = None

    def header(self, name: str):
        return self.headers.get(name.lower())

    def text(self) -> str:
        return self.raw.decode("utf-8", errors="replace")


class Checks:
    def __init__(self) -> None:
        self.passed = 0

    def ok(self, condition: bool, message: str) -> None:
        if not condition:
            raise AssertionError(message)
        self.passed += 1

    def eq(self, actual, expected, message: str) -> None:
        if actual != expected:
            raise AssertionError(f"{message}: expected {expected!r}, got {actual!r}")
        self.passed += 1


CHECKS = Checks()


def section(title: str) -> None:
    print(f"[section] {title}", flush=True)


def _send(
    method: str,
    path: str,
    payload=None,
    raw_body=None,
    headers=None,
    timeout: float = BODY_TIMEOUT,
) -> HttpResponse:
    hdrs = dict(headers or {})
    if raw_body is not None:
        data = raw_body.encode("utf-8") if isinstance(raw_body, str) else raw_body
        hdrs.setdefault("Content-Type", "application/json")
    elif payload is not None:
        data = json.dumps(payload).encode("utf-8")
        hdrs.setdefault("Content-Type", "application/json")
    else:
        data = None
    req = urllib.request.Request(BASE_URL + path, data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            headers_out = {key.lower(): value for key, value in resp.headers.items()}
            return HttpResponse(resp.status, headers_out, resp.read())
    except urllib.error.HTTPError as exc:
        headers_out = {key.lower(): value for key, value in exc.headers.items()}
        return HttpResponse(exc.code, headers_out, exc.read())


def bootstrap_admin() -> str:
    with AUTH_LOCK:
        if AUTH_STATE["admin_token"]:
            return AUTH_STATE["admin_token"]
        resp = _send(
            "POST",
            "/v1/auth/bootstrap",
            payload={"actor_id": ADMIN_ACTOR_ID, "display_name": "E2E Local Admin"},
            headers={"Authorization": f"Bearer {BOOTSTRAP_TOKEN}"},
        )
        if resp.status != 200 or not isinstance(resp.json, dict) or "token" not in resp.json:
            raise RuntimeError(f"bootstrap failed: {resp.status} {resp.text()}")
        AUTH_STATE["admin_token"] = resp.json["token"]
        return AUTH_STATE["admin_token"]


def _admin_headers() -> dict:
    return {"Authorization": f"Bearer {bootstrap_admin()}"}


def _valid_actor_ref(actor_id) -> bool:
    return (
        isinstance(actor_id, str)
        and 1 <= len(actor_id) <= 200
        and not any(ch.isspace() or ord(ch) < 32 for ch in actor_id)
    )


def ensure_actor_token(actor_id: str) -> str:
    with AUTH_LOCK:
        if actor_id in AUTH_STATE["tokens"]:
            return AUTH_STATE["tokens"][actor_id]
        resp = _send(
            "POST",
            "/v1/actors",
            payload={"actor_id": actor_id},
            headers=_admin_headers(),
        )
        if resp.status == 409:
            quoted = urllib.parse.quote(actor_id, safe="")
            resp = _send(
                "POST",
                f"/v1/actors/{quoted}/tokens/rotate",
                headers=_admin_headers(),
            )
        if resp.status not in (200, 201) or not isinstance(resp.json, dict):
            raise RuntimeError(f"ensure actor {actor_id} failed: {resp.status} {resp.text()}")
        token = resp.json["token"]
        AUTH_STATE["tokens"][actor_id] = token
        return token


_SCOPE_RE = None


def _scope_from_path(path: str):
    global _SCOPE_RE
    if _SCOPE_RE is None:
        import re

        _SCOPE_RE = re.compile(r"^/v1/tenants/([^/]+)/factories/([^/]+)/")
    match = _SCOPE_RE.match(path)
    if not match:
        return None
    tenant_id, factory_id = match.group(1), match.group(2)
    try:
        uuid.UUID(tenant_id)
        uuid.UUID(factory_id)
    except ValueError:
        return None
    return tenant_id, factory_id


def ensure_membership(tenant_id: str, factory_id: str, actor_id: str, role) -> None:
    if role not in VALID_ROLES:
        return
    key = (tenant_id, factory_id, actor_id, role)
    with AUTH_LOCK:
        if key in AUTH_STATE["memberships"]:
            return
        resp = _send(
            "POST",
            f"/v1/tenants/{tenant_id}/factories/{factory_id}/memberships",
            payload={"actor_id": actor_id, "role": role},
            headers=_admin_headers(),
        )
        if resp.status == 404:
            # Scope does not exist; negative scope tests expect the API's
            # own not_found response rather than a harness failure.
            return
        if resp.status != 200:
            raise RuntimeError(
                f"ensure membership {key} failed: {resp.status} {resp.text()}"
            )
        AUTH_STATE["memberships"].add(key)


def http(
    method: str,
    path: str,
    payload=None,
    raw_body=None,
    headers=None,
    timeout: float = BODY_TIMEOUT,
    token=OMIT,
) -> HttpResponse:
    hdrs = dict(headers or {})
    has_auth = any(key.lower() == "authorization" for key in hdrs)
    if not has_auth:
        if token is NO_AUTH:
            pass
        elif token is not OMIT:
            hdrs["Authorization"] = f"Bearer {token}"
        elif path.startswith("/v1/"):
            chosen = None
            if isinstance(payload, dict):
                actor_id = payload.get("actor_id")
                if _valid_actor_ref(actor_id) and actor_id != ADMIN_ACTOR_ID:
                    chosen = ensure_actor_token(actor_id)
                    scope = _scope_from_path(path)
                    if scope is not None:
                        ensure_membership(
                            scope[0], scope[1], actor_id, payload.get("actor_role")
                        )
            hdrs["Authorization"] = f"Bearer {chosen or bootstrap_admin()}"
    return _send(
        method,
        path,
        payload=payload,
        raw_body=raw_body,
        headers=hdrs,
        timeout=timeout,
    )


def compose(*args: str, timeout: float = 120.0) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["docker", "compose", *args],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )


_CONTAINER_IDS = {}


def _service_container(service: str) -> str:
    container_id = _CONTAINER_IDS.get(service)
    if container_id:
        return container_id
    proc = compose("ps", "-q", service)
    stdout = (proc.stdout or "").strip()
    if proc.returncode != 0 or not stdout:
        raise RuntimeError(
            f"could not resolve container id for service {service}: {proc.stderr.strip()}"
        )
    container_id = stdout.splitlines()[0].strip()
    _CONTAINER_IDS[service] = container_id
    return container_id


def _docker_exec(service: str, *args: str, timeout: float = 120.0) -> subprocess.CompletedProcess:
    # Call docker exec with the cached container id instead of `docker compose
    # exec` so the many psql/mongosh checks do not pay compose CLI startup each
    # time (e2e has a time-sensitive summary window later in the suite).
    return subprocess.run(
        ["docker", "exec", "-i", _service_container(service), *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )


def psql(sql: str) -> str:
    proc = _docker_exec(
        "postgres",
        "psql",
        "-U",
        "factoryboy",
        "-d",
        "factoryboy",
        "-v",
        "ON_ERROR_STOP=1",
        "-t",
        "-A",
        "-c",
        sql,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"psql failed ({proc.returncode}): {proc.stderr.strip()}\nSQL: {sql}")
    return proc.stdout.strip()


def psql_expect_error(sql: str) -> subprocess.CompletedProcess:
    return _docker_exec(
        "postgres",
        "psql",
        "-U",
        "factoryboy",
        "-d",
        "factoryboy",
        "-v",
        "ON_ERROR_STOP=1",
        "-t",
        "-A",
        "-c",
        sql,
    )


def mongo_json(js_body: str):
    script = f"print(JSON.stringify((() => {{ {js_body} }})()))"
    proc = _docker_exec(
        "mongo",
        "mongosh",
        "--quiet",
        "factoryboy",
        "--eval",
        script,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"mongosh failed ({proc.returncode}): {proc.stderr.strip()}\nJS: {script}"
        )
    for line in reversed(proc.stdout.splitlines()):
        stripped = line.strip()
        if stripped.startswith("{") or stripped.startswith("["):
            return json.loads(stripped)
    raise RuntimeError(f"mongosh produced no JSON output: {proc.stdout!r}")


def assert_error(resp: HttpResponse, status: int, code: str, label: str) -> dict:
    CHECKS.eq(resp.status, status, f"{label}: HTTP status")
    body = resp.json
    CHECKS.ok(isinstance(body, dict), f"{label}: body must be a JSON object")
    err = body.get("error")
    CHECKS.ok(isinstance(err, dict), f"{label}: body must use the error envelope")
    CHECKS.eq(err.get("code"), code, f"{label}: error code")
    CHECKS.ok(
        isinstance(err.get("message"), str) and bool(err["message"]),
        f"{label}: error message must be a non-empty string",
    )
    CHECKS.ok(isinstance(err.get("details"), dict), f"{label}: details must be an object")
    CHECKS.ok("replayed" not in body, f"{label}: error body must not contain replayed")
    return body


def assert_applied(
    resp: HttpResponse, status: int, event_id: str, replayed: bool, label: str
) -> dict:
    CHECKS.eq(resp.status, status, f"{label}: HTTP status")
    body = resp.json
    CHECKS.ok(isinstance(body, dict), f"{label}: body must be a JSON object")
    CHECKS.eq(body.get("event_id"), event_id, f"{label}: event_id")
    CHECKS.eq(body.get("outcome"), "applied", f"{label}: outcome")
    CHECKS.eq(body.get("replayed"), replayed, f"{label}: replayed flag")
    header = resp.header("idempotent-replay")
    if replayed:
        CHECKS.eq(header, "true", f"{label}: Idempotent-Replay header")
    else:
        CHECKS.ok(header is None, f"{label}: no Idempotent-Replay header on first apply")
    snapshot = body.get("ticket")
    CHECKS.ok(isinstance(snapshot, dict), f"{label}: ticket snapshot present")
    return body


def wait_ready(predicate, timeout: float = 30.0, interval: float = 0.5) -> dict:
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        resp = http("GET", "/readyz", timeout=5.0)
        last = resp
        if resp.status == 200 and isinstance(resp.json, dict) and predicate(resp.json):
            return resp.json
        time.sleep(interval)
    raise AssertionError(
        f"/readyz condition not met within {timeout}s; last status={last.status if last else None} "
        f"body={last.json if last else None}"
    )


def wait_timeline(
    tenant_id: str,
    factory_id: str,
    ticket_id: str,
    expected_events: list,
    timeout: float = 30.0,
    interval: float = 0.4,
) -> dict:
    deadline = time.time() + timeout
    path = f"/v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}/timeline"
    last = None
    while time.time() < deadline:
        resp = http("GET", path, timeout=10.0)
        last = resp
        if resp.status == 200 and isinstance(resp.json, dict):
            events = resp.json.get("events")
            if isinstance(events, list):
                if len(events) == len(expected_events):
                    return resp.json
                if len(events) > len(expected_events):
                    raise AssertionError(
                        f"timeline for {ticket_id} has {len(events)} events, "
                        f"expected at most {len(expected_events)}"
                    )
        elif resp.status not in (503,):
            raise AssertionError(
                f"unexpected timeline status {resp.status}: {resp.text()[:300]}"
            )
        time.sleep(interval)
    raise AssertionError(
        f"timeline for {ticket_id} did not reach {len(expected_events)} events; "
        f"last status={last.status if last else None} body={last.json if last else None}"
    )


def wait_pending_zero(prefix: str, timeout: float = 30.0) -> None:
    deadline = time.time() + timeout
    sql = (
        "SELECT count(*) FROM projection_outbox "
        f"WHERE event_id LIKE '{prefix}-%' AND processed_at IS NULL"
    )
    last = None
    while time.time() < deadline:
        last = psql(sql)
        if last == "0":
            return
        time.sleep(0.4)
    raise AssertionError(
        f"projection outbox still has pending rows for {prefix}: {last}"
    )


def utc_stamp(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


BASE_TIME = datetime.now(timezone.utc).replace(microsecond=0) - timedelta(hours=2)


def ts(offset_seconds: int) -> str:
    return utc_stamp(BASE_TIME + timedelta(seconds=offset_seconds))


def tenant_payload(name: str) -> dict:
    return {"name": name}


def factory_payload(name: str, currency=OMIT, **overrides) -> dict:
    payload = {
        "name": name,
        "timezone": "Asia/Kolkata",
        "language": "en",
    }
    if currency is not OMIT:
        payload["currency"] = currency
    payload.update(overrides)
    return payload


def asset_payload(name: str, qr_code: str, description=OMIT, **overrides) -> dict:
    payload = {
        "name": name,
        "line": "Press Line 1",
        "location": "Bay 2",
        "criticality": "high",
        "qr_code": qr_code,
    }
    if description is not OMIT:
        payload["description"] = description
    payload.update(overrides)
    return payload


def ticket_payload(
    event_id: str,
    asset_id: str,
    actor_role: str,
    occurred_at: str,
    actor_id: str,
    **extra,
) -> dict:
    payload = {
        "event_id": event_id,
        "asset_id": asset_id,
        "actor_id": actor_id,
        "actor_role": actor_role,
        "occurred_at": occurred_at,
    }
    payload.update(extra)
    return payload


def trans_payload(
    event_id: str,
    event_type: str,
    actor_role: str,
    expected_status: str,
    expected_cycle_no: int,
    occurred_at: str,
    actor_id: str,
    reason=OMIT,
    **extra,
) -> dict:
    payload = {
        "event_id": event_id,
        "event_type": event_type,
        "actor_id": actor_id,
        "actor_role": actor_role,
        "occurred_at": occurred_at,
        "expected_status": expected_status,
        "expected_cycle_no": expected_cycle_no,
    }
    if reason is not OMIT:
        payload["reason"] = reason
    payload.update(extra)
    return payload


def ticket_path(tenant_id: str, factory_id: str, ticket_id: str) -> str:
    return f"/v1/tenants/{tenant_id}/factories/{factory_id}/tickets/{ticket_id}"


def timeline_path(tenant_id: str, factory_id: str, ticket_id: str) -> str:
    return f"{ticket_path(tenant_id, factory_id, ticket_id)}/timeline"


def post_transition(
    tenant_id: str, factory_id: str, ticket_id: str, payload: dict, timeout: float = BODY_TIMEOUT
) -> HttpResponse:
    return http(
        "POST",
        f"{ticket_path(tenant_id, factory_id, ticket_id)}/transitions",
        payload,
        timeout=timeout,
    )


def run_suite() -> None:
    rid = f"{int(time.time())}-{uuid.uuid4().hex[:8]}"
    prefix = f"e2e-{rid}"
    print(f"Run ID: {rid} (base {BASE_URL})")

    # ------------------------------------------------------------------ 1
    section("1. Health and readiness")
    resp = http("GET", "/healthz")
    CHECKS.eq(resp.status, 200, "GET /healthz status")
    CHECKS.eq(
        resp.json,
        {"status": "ok", "service": "factoryboy-engine", "engine_abi_version": 1},
        "/healthz body",
    )
    resp = http("GET", "/readyz")
    CHECKS.eq(resp.status, 200, "GET /readyz status")
    CHECKS.eq(resp.json.get("status"), "ok", "/readyz status field")
    CHECKS.eq(resp.json.get("engine_abi_version"), 1, "/readyz engine_abi_version")
    CHECKS.eq(
        resp.json.get("components"),
        {"engine": "ok", "postgres": "ok", "redis": "ok", "mongo": "ok"},
        "/readyz components",
    )

    # ------------------------------------------------------------------ 2
    section("2. Create tenant, factory, asset; conflicts and validation")
    resp = http("POST", "/v1/tenants", tenant_payload(f"  Tenant A {rid}  "))
    CHECKS.eq(resp.status, 201, "create tenant A status")
    tenant_a_body = resp.json
    CHECKS.eq(tenant_a_body.get("name"), f"Tenant A {rid}", "tenant name trimmed")
    CHECKS.ok(tenant_a_body.get("created_at", "").endswith("Z"), "tenant created_at UTC Z")
    tenant_a = tenant_a_body["id"]
    uuid.UUID(tenant_a)

    assert_error(http("POST", "/v1/tenants", {}), 400, "invalid_request", "tenant missing name")
    assert_error(
        http("POST", "/v1/tenants", tenant_payload("   ")),
        400,
        "invalid_request",
        "tenant blank name",
    )
    assert_error(
        http("POST", "/v1/tenants", {"name": "x", "extra": True}),
        400,
        "invalid_request",
        "tenant unknown field",
    )
    assert_error(
        http("POST", "/v1/tenants", raw_body='{"name":'),
        400,
        "invalid_request",
        "tenant malformed JSON",
    )
    assert_error(
        http("POST", "/v1/tenants", {"name": 123}),
        400,
        "invalid_request",
        "tenant wrong type",
    )
    assert_error(
        http("POST", "/v1/tenants", tenant_payload("x" * 201)),
        400,
        "invalid_request",
        "tenant overlong name",
    )

    resp = http(
        "POST",
        f"/v1/tenants/{tenant_a}/factories",
        factory_payload(
            f"  Factory A {rid}  ",
            currency=" inr ",
            timezone="  Asia/Kolkata  ",
            language="  en  ",
        ),
    )
    CHECKS.eq(resp.status, 201, "create factory A status")
    factory_a_body = resp.json
    factory_a = factory_a_body["id"]
    CHECKS.eq(factory_a_body.get("tenant_id"), tenant_a, "factory tenant_id")
    CHECKS.eq(factory_a_body.get("name"), f"Factory A {rid}", "factory name trimmed")
    CHECKS.eq(factory_a_body.get("timezone"), "Asia/Kolkata", "factory timezone trimmed")
    CHECKS.eq(factory_a_body.get("language"), "en", "factory language trimmed")
    CHECKS.eq(factory_a_body.get("currency"), "INR", "factory currency normalized")
    CHECKS.ok(factory_a_body.get("created_at", "").endswith("Z"), "factory created_at Z")

    for bad_currency, label in (
        ("IN", "currency too short"),
        ("RUPEE", "currency too long"),
        ("12A", "currency non-alpha"),
    ):
        assert_error(
            http(
                "POST",
                f"/v1/tenants/{tenant_a}/factories",
                factory_payload(f"Bad {rid}", currency=bad_currency),
            ),
            400,
            "invalid_request",
            label,
        )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories",
            {"name": "No TZ", "language": "en"},
        ),
        400,
        "invalid_request",
        "factory missing timezone",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories",
            factory_payload("x", bogus=1),
        ),
        400,
        "invalid_request",
        "factory unknown field",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{uuid.uuid4()}/factories",
            factory_payload("Missing tenant"),
        ),
        404,
        "not_found",
        "factory missing tenant",
    )
    assert_error(
        http("POST", "/v1/tenants/not-a-uuid/factories", factory_payload("Bad UUID")),
        400,
        "invalid_request",
        "factory malformed tenant UUID",
    )

    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant B {rid}"))
    CHECKS.eq(resp.status, 201, "create tenant B status")
    tenant_b = resp.json["id"]
    resp = http("POST", f"/v1/tenants/{tenant_b}/factories", factory_payload(f"Factory B {rid}"))
    CHECKS.eq(resp.status, 201, "create factory B default currency status")
    factory_b_body = resp.json
    factory_b = factory_b_body["id"]
    CHECKS.eq(factory_b_body.get("currency"), "INR", "factory default currency INR")

    qr_a = f"QR-A-{rid}"
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_a}/factories/{factory_a}/assets",
        asset_payload(
            f"  Asset A {rid}  ",
            f"  {qr_a}  ",
            description=f"  Main press {rid}  ",
        ),
    )
    CHECKS.eq(resp.status, 201, "create asset A status")
    asset_a_body = resp.json
    asset_a = asset_a_body["id"]
    CHECKS.eq(asset_a_body.get("tenant_id"), tenant_a, "asset tenant_id")
    CHECKS.eq(asset_a_body.get("factory_id"), factory_a, "asset factory_id")
    CHECKS.eq(asset_a_body.get("name"), f"Asset A {rid}", "asset name trimmed")
    CHECKS.eq(asset_a_body.get("description"), f"Main press {rid}", "asset description trimmed")
    CHECKS.eq(asset_a_body.get("line"), "Press Line 1", "asset line")
    CHECKS.eq(asset_a_body.get("location"), "Bay 2", "asset location")
    CHECKS.eq(asset_a_body.get("criticality"), "high", "asset criticality")
    CHECKS.eq(asset_a_body.get("qr_code"), qr_a, "asset qr_code trimmed")
    CHECKS.ok(asset_a_body.get("created_at", "").endswith("Z"), "asset created_at Z")

    dup_body = assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/assets",
            asset_payload(f"Duplicate QR asset {rid}", qr_a),
        ),
        409,
        "qr_code_conflict",
        "duplicate QR in factory",
    )
    CHECKS.eq(dup_body["error"]["details"].get("qr_code"), qr_a, "duplicate QR detail")

    resp = http(
        "POST",
        f"/v1/tenants/{tenant_a}/factories/{factory_a}/assets",
        asset_payload(f"Asset A2 {rid}", f"QR-A2-{rid}", description="   "),
    )
    CHECKS.eq(resp.status, 201, "create asset A2 status")
    CHECKS.eq(resp.json.get("description"), None, "blank asset description normalized null")

    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_b}/assets",
            asset_payload("Cross factory", f"QR-X-{rid}"),
        ),
        404,
        "not_found",
        "asset under wrong factory scope",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{uuid.uuid4()}/factories/{uuid.uuid4()}/assets",
            asset_payload("Missing scope", f"QR-M-{rid}"),
        ),
        404,
        "not_found",
        "asset missing tenant/factory",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/assets",
            asset_payload("   ", f"QR-E-{rid}"),
        ),
        400,
        "invalid_request",
        "asset blank name",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/assets",
            asset_payload("Long desc", f"QR-D-{rid}", description="d" * 501),
        ),
        400,
        "invalid_request",
        "asset description too long",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/assets",
            {"name": "No QR", "line": "L", "location": "Loc", "criticality": "low"},
        ),
        400,
        "invalid_request",
        "asset missing qr_code",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/assets",
            asset_payload("Extra", f"QR-U-{rid}", bogus=1),
        ),
        400,
        "invalid_request",
        "asset unknown field",
    )
    assert_error(
        http(
            "POST",
            "/v1/tenants/not-a-uuid/factories/also-bad/assets",
            asset_payload("Bad UUID", f"QR-B-{rid}"),
        ),
        400,
        "invalid_request",
        "asset malformed tenant UUID path",
    )

    resp = http(
        "POST",
        f"/v1/tenants/{tenant_b}/factories/{factory_b}/assets",
        asset_payload(f"Asset B {rid}", f"QR-B-{rid}"),
    )
    CHECKS.eq(resp.status, 201, "create asset B status")
    asset_b = resp.json["id"]

    # Ticket creation payload validation (no valid ticket created yet)
    valid_ticket_base = ticket_payload(
        f"{prefix}-invalid-base", asset_a, "operator_reporter", ts(0), "op-1"
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            {**valid_ticket_base, "actor_role": "admin"},
        ),
        400,
        "invalid_request",
        "ticket unknown actor_role",
    )
    missing_event = dict(valid_ticket_base)
    missing_event.pop("event_id")
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            missing_event,
        ),
        400,
        "invalid_request",
        "ticket missing event_id",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            {**valid_ticket_base, "bogus": 1},
        ),
        400,
        "invalid_request",
        "ticket unknown field",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            {**valid_ticket_base, "event_id": "bad id!"},
        ),
        400,
        "invalid_request",
        "ticket bad event_id characters",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            {**valid_ticket_base, "occurred_at": "2026-12-29T10:00:00"},
        ),
        400,
        "invalid_request",
        "ticket occurred_at without offset",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            {**valid_ticket_base, "asset_id": "not-a-uuid"},
        ),
        400,
        "invalid_request",
        "ticket malformed asset_id",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/not-a-uuid/factories/{uuid.uuid4()}/tickets",
            valid_ticket_base,
        ),
        400,
        "invalid_request",
        "ticket malformed path UUID",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            ticket_payload(
                f"{prefix}-invalid-asset", str(uuid.uuid4()), "operator_reporter", ts(0), "op-1"
            ),
        ),
        404,
        "not_found",
        "ticket creation missing asset",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            ticket_payload(
                f"{prefix}-invalid-scope", asset_b, "operator_reporter", ts(0), "op-1"
            ),
        ),
        404,
        "not_found",
        "ticket creation asset out of scope",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE asset_id = '{asset_a}'"),
        "0",
        "no ticket rows created by invalid ticket requests",
    )
    CHECKS.eq(
        psql(
            f"SELECT count(*) FROM event_ledger WHERE event_id LIKE '{prefix}-invalid-%'"
        ),
        "0",
        "invalid ticket creation requests are not ledgered",
    )
    CHECKS.eq(
        psql(
            f"SELECT count(*) FROM projection_outbox WHERE event_id LIKE '{prefix}-invalid-%'"
        ),
        "0",
        "invalid ticket creation requests are not outboxed",
    )

    # ------------------------------------------------------------------ 3
    section("3. Ticket creation, idempotent replay, and conflict")
    t1_create_event = f"{prefix}-t1-create"
    t1_create_payload = ticket_payload(
        t1_create_event,
        asset_a,
        "operator_reporter",
        ts(0),
        "op-1",
        source_submission_id=f"odk-sub-{rid}",
        source_form_version="form-v1",
    )
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
        t1_create_payload,
    )
    body = assert_applied(resp, 201, t1_create_event, False, "create ticket T1")
    t1 = body["ticket"]["id"]
    uuid.UUID(t1)
    expected_t1_snapshot = {
        "id": t1,
        "tenant_id": tenant_a,
        "factory_id": factory_a,
        "asset_id": asset_a,
        "status": "New",
        "cycle_no": 1,
        "version": 1,
        "created_at": ts(0),
        "updated_at": ts(0),
        "cycles": [
            {
                "cycle_no": 1,
                "opened_at": ts(0),
                "acknowledged_at": None,
                "resolved_at": None,
                "verified_at": None,
                "ended_at": None,
                "ended_reason": None,
            }
        ],
    }
    CHECKS.eq(body["ticket"], expected_t1_snapshot, "T1 creation snapshot")

    resp = http(
        "POST",
        f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
        t1_create_payload,
    )
    replay = assert_applied(resp, 200, t1_create_event, True, "replay ticket creation T1")
    CHECKS.eq(replay["ticket"], expected_t1_snapshot, "T1 creation replay snapshot same")

    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            {**t1_create_payload, "occurred_at": ts(5)},
        ),
        409,
        "event_id_conflict",
        "reuse creation event_id with different payload",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{t1_create_event}'"),
        "1",
        "T1 creation ledger row count",
    )
    CHECKS.eq(
        psql(
            "SELECT outcome || '|' || coalesce(error_code, 'null') FROM event_ledger "
            f"WHERE event_id = '{t1_create_event}'"
        ),
        "applied|null",
        "T1 creation ledger outcome",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE asset_id = '{asset_a}'"),
        "1",
        "T1 creation ticket row count",
    )

    # Existing creation event_id is replayed/conflicted from the ledger before
    # any asset-scope lookup, even when the submitted asset is missing/out of scope.
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            {**t1_create_payload, "asset_id": str(uuid.uuid4())},
        ),
        409,
        "event_id_conflict",
        "existing creation event_id conflicts before asset lookup",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_b}/factories/{factory_b}/tickets",
            t1_create_payload,
        ),
        409,
        "event_id_conflict",
        "existing creation event_id conflicts across factory scope before asset lookup",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{t1_create_event}'"),
        "1",
        "pre-asset creation conflict adds no ledger row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id = '{t1_create_event}'"),
        "1",
        "pre-asset creation conflict adds no outbox row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE asset_id = '{asset_a}'"),
        "1",
        "pre-asset creation conflict adds no ticket row",
    )

    creation_role_event = f"{prefix}-create-role-reject"
    before_tickets = psql(f"SELECT count(*) FROM tickets WHERE asset_id = '{asset_a}'")
    body = assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
            ticket_payload(
                creation_role_event, asset_a, "owner_manager", ts(1), "owner-1"
            ),
        ),
        403,
        "role_not_allowed",
        "creation by non-operator role",
    )
    CHECKS.eq(body["error"]["details"].get("actor_role"), "owner_manager", "creation role detail")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{creation_role_event}'"),
        "0",
        "role-rejected creation not ledgered",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id = '{creation_role_event}'"),
        "0",
        "role-rejected creation not outboxed",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE asset_id = '{asset_a}'"),
        before_tickets,
        "role-rejected creation creates no ticket",
    )

    # ------------------------------------------------------------------ 4
    section("4. Happy path Ack/Resolve/Verify and replay of old Ack")
    t1_ack_event = f"{prefix}-t1-ack"
    t1_ack_payload = trans_payload(
        t1_ack_event,
        "ticket.acknowledged",
        "supervisor_technician",
        "New",
        1,
        ts(10),
        "sup-1",
    )
    resp = post_transition(tenant_a, factory_a, t1, t1_ack_payload)
    ack_body = assert_applied(resp, 200, t1_ack_event, False, "T1 ack")
    ack_ticket = ack_body["ticket"]
    CHECKS.eq(ack_ticket["status"], "Acknowledged", "T1 ack status")
    CHECKS.eq(ack_ticket["version"], 2, "T1 ack version")
    CHECKS.eq(ack_ticket["cycle_no"], 1, "T1 ack cycle_no")
    CHECKS.eq(ack_ticket["updated_at"], ts(10), "T1 ack updated_at")
    CHECKS.eq(ack_ticket["cycles"][0]["acknowledged_at"], ts(10), "T1 ack timestamp")
    CHECKS.eq(ack_ticket["cycles"][0]["resolved_at"], None, "T1 ack no resolved_at")

    resp = post_transition(
        tenant_a,
        factory_a,
        t1,
        trans_payload(
            f"{prefix}-t1-resolve",
            "ticket.resolved",
            "supervisor_technician",
            "Acknowledged",
            1,
            ts(20),
            "sup-1",
        ),
    )
    resolved_body = assert_applied(resp, 200, f"{prefix}-t1-resolve", False, "T1 resolve")
    CHECKS.eq(resolved_body["ticket"]["status"], "Resolved", "T1 resolve status")
    CHECKS.eq(resolved_body["ticket"]["version"], 3, "T1 resolve version")
    CHECKS.eq(
        resolved_body["ticket"]["cycles"][0]["resolved_at"], ts(20), "T1 resolve timestamp"
    )
    CHECKS.eq(
        resolved_body["ticket"]["cycles"][0]["verified_at"], None, "T1 resolve no verified_at"
    )

    resp = post_transition(
        tenant_a,
        factory_a,
        t1,
        trans_payload(
            f"{prefix}-t1-verify",
            "ticket.verified",
            "operator_reporter",
            "Resolved",
            1,
            ts(30),
            "op-1",
        ),
    )
    verified_body = assert_applied(resp, 200, f"{prefix}-t1-verify", False, "T1 verify")
    verified_ticket = verified_body["ticket"]
    CHECKS.eq(verified_ticket["status"], "Verified", "T1 verify status")
    CHECKS.eq(verified_ticket["version"], 4, "T1 verify version")
    CHECKS.eq(verified_ticket["updated_at"], ts(30), "T1 verify updated_at")
    CHECKS.eq(verified_ticket["cycles"][0]["verified_at"], ts(30), "T1 verify timestamp")
    CHECKS.eq(verified_ticket["cycles"][0]["ended_at"], None, "T1 verify no ended_at")
    CHECKS.eq(verified_ticket["cycles"][0]["ended_reason"], None, "T1 verify no ended_reason")

    resp = http("GET", ticket_path(tenant_a, factory_a, t1))
    CHECKS.eq(resp.status, 200, "GET T1 verified status")
    CHECKS.eq(resp.json, verified_ticket, "GET T1 matches verified snapshot")

    resp = post_transition(tenant_a, factory_a, t1, t1_ack_payload)
    replay_ack = assert_applied(resp, 200, t1_ack_event, True, "replay old T1 ack")
    CHECKS.eq(replay_ack["ticket"], ack_ticket, "old ack replay returns original Acknowledged snapshot")
    CHECKS.eq(replay_ack["ticket"]["status"], "Acknowledged", "old ack replay status")
    resp = http("GET", ticket_path(tenant_a, factory_a, t1))
    CHECKS.eq(resp.status, 200, "GET T1 after old ack replay")
    CHECKS.eq(resp.json, verified_ticket, "canonical T1 remains Verified after old ack replay")

    # ------------------------------------------------------------------ 5
    section("5. Full lifecycle, rejections, ledger replay, and cycles")
    t2_create_event = f"{prefix}-t2-create"
    t2_ack1 = f"{prefix}-t2-ack1"
    t2_resolve1 = f"{prefix}-t2-resolve1"
    t2_stilldown = f"{prefix}-t2-stilldown"
    t2_ack2 = f"{prefix}-t2-ack2"
    t2_resolve2 = f"{prefix}-t2-resolve2"
    t2_reopen_fv = f"{prefix}-t2-reopen-fv"
    t2_ack3 = f"{prefix}-t2-ack3"
    t2_resolve3 = f"{prefix}-t2-resolve3"
    t2_verify = f"{prefix}-t2-verify"
    t2_reopen_rec = f"{prefix}-t2-reopen-rec"
    t2_rej_resolve = f"{prefix}-t2-reject-resolve"
    t2_rej_role_owner = f"{prefix}-t2-role-owner-stilldown"
    t2_rej_role_sup = f"{prefix}-t2-role-sup-verify"
    t2_rej_stale_status = f"{prefix}-t2-stale-status"
    t2_rej_stale_cycle = f"{prefix}-t2-stale-cycle"

    resp = http(
        "POST",
        f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
        ticket_payload(t2_create_event, asset_a, "operator_reporter", ts(100), "op-1"),
    )
    body = assert_applied(resp, 201, t2_create_event, False, "create ticket T2")
    t2 = body["ticket"]["id"]
    CHECKS.eq(body["ticket"]["status"], "New", "T2 creation status")
    CHECKS.eq(body["ticket"]["cycle_no"], 1, "T2 creation cycle_no")
    CHECKS.eq(body["ticket"]["version"], 1, "T2 creation version")
    CHECKS.eq(body["ticket"]["created_at"], ts(100), "T2 creation created_at")
    CHECKS.eq(len(body["ticket"]["cycles"]), 1, "T2 creation cycles")

    def expect_transition_validation_error(event_id, mutate, label):
        payload = trans_payload(
            event_id,
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            ts(105),
            "sup-1",
        )
        mutate(payload)
        resp = post_transition(tenant_a, factory_a, t2, payload)
        assert_error(resp, 400, "invalid_request", label)
        CHECKS.ok(
            resp.header("idempotent-replay") is None,
            f"{label}: no Idempotent-Replay header",
        )

    expect_transition_validation_error(
        f"{prefix}-val-closed",
        lambda p: p.update({"expected_status": "Closed"}),
        "transition expected_status Closed",
    )
    expect_transition_validation_error(
        f"{prefix}-val-created",
        lambda p: p.update({"event_type": "ticket.created"}),
        "transition event_type ticket.created",
    )
    expect_transition_validation_error(
        f"{prefix}-val-role",
        lambda p: p.update({"actor_role": "admin"}),
        "transition unknown actor_role",
    )
    expect_transition_validation_error(
        f"{prefix}-val-cycle0",
        lambda p: p.update({"expected_cycle_no": 0}),
        "transition expected_cycle_no zero",
    )
    expect_transition_validation_error(
        f"{prefix}-val-cyclebig",
        lambda p: p.update({"expected_cycle_no": 2147483648}),
        "transition expected_cycle_no above i32 max",
    )
    expect_transition_validation_error(
        f"{prefix}-val-reopen-noreason",
        lambda p: p.update({"event_type": "ticket.reopened"}),
        "transition reopened without reason",
    )
    expect_transition_validation_error(
        f"{prefix}-val-reopen-badreason",
        lambda p: p.update({"event_type": "ticket.reopened", "reason": "other"}),
        "transition reopened with unknown reason",
    )
    expect_transition_validation_error(
        f"{prefix}-val-stilldown-reason",
        lambda p: p.update({"event_type": "ticket.still_down", "reason": "still_down"}),
        "transition still_down with reason",
    )
    expect_transition_validation_error(
        f"{prefix}-val-unknown",
        lambda p: p.update({"bogus": 1}),
        "transition unknown field",
    )
    expect_transition_validation_error(
        f"{prefix}-val-time",
        lambda p: p.update({"occurred_at": "not-a-timestamp"}),
        "transition malformed occurred_at",
    )
    expect_transition_validation_error(
        f"{prefix}-val-missing-event",
        lambda p: p.pop("event_id", None),
        "transition missing event_id",
    )
    expect_transition_validation_error(
        f"{prefix}-val-empty-actor",
        lambda p: p.update({"actor_id": "   "}),
        "transition blank actor_id",
    )
    expect_transition_validation_error(
        f"{prefix}-val-bad-event",
        lambda p: p.update({"event_id": "bad id!"}),
        "transition invalid event_id characters",
    )
    assert_error(
        http(
            "POST",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets/not-a-uuid/transitions",
            trans_payload(
                f"{prefix}-val-path",
                "ticket.acknowledged",
                "supervisor_technician",
                "New",
                1,
                ts(105),
                "sup-1",
            ),
        ),
        400,
        "invalid_request",
        "transition malformed ticket UUID path",
    )
    assert_error(
        post_transition(
            tenant_a,
            factory_a,
            str(uuid.uuid4()),
            trans_payload(
                f"{prefix}-val-missing-ticket",
                "ticket.acknowledged",
                "supervisor_technician",
                "New",
                1,
                ts(105),
                "sup-1",
            ),
        ),
        404,
        "not_found",
        "transition missing ticket",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id LIKE '{prefix}-val-%'"),
        "0",
        "transition validation failures and missing ticket not ledgered",
    )

    def apply_t2(
        event_id,
        event_type,
        role,
        actor,
        expected_status,
        expected_cycle,
        occurred_at,
        reason=OMIT,
        label="",
    ):
        payload = trans_payload(
            event_id,
            event_type,
            role,
            expected_status,
            expected_cycle,
            occurred_at,
            actor,
            reason=reason,
        )
        resp = post_transition(tenant_a, factory_a, t2, payload)
        applied = assert_applied(resp, 200, event_id, False, label or event_id)
        return applied["ticket"], payload

    snap, _ = apply_t2(
        t2_ack1,
        "ticket.acknowledged",
        "supervisor_technician",
        "sup-1",
        "New",
        1,
        ts(110),
        label="T2 ack1",
    )
    CHECKS.eq(snap["status"], "Acknowledged", "T2 ack1 status")
    CHECKS.eq(snap["cycle_no"], 1, "T2 ack1 cycle_no")
    CHECKS.eq(snap["version"], 2, "T2 ack1 version")
    CHECKS.eq(snap["updated_at"], ts(110), "T2 ack1 updated_at")
    CHECKS.eq(snap["cycles"][0]["acknowledged_at"], ts(110), "T2 ack1 timestamp")
    CHECKS.eq(snap["cycles"][0]["resolved_at"], None, "T2 ack1 no resolved_at")

    snap, _ = apply_t2(
        t2_resolve1,
        "ticket.resolved",
        "supervisor_technician",
        "sup-1",
        "Acknowledged",
        1,
        ts(120),
        label="T2 resolve1",
    )
    CHECKS.eq(snap["status"], "Resolved", "T2 resolve1 status")
    CHECKS.eq(snap["cycle_no"], 1, "T2 resolve1 cycle_no")
    CHECKS.eq(snap["version"], 3, "T2 resolve1 version")
    CHECKS.eq(snap["updated_at"], ts(120), "T2 resolve1 updated_at")
    CHECKS.eq(snap["cycles"][0]["resolved_at"], ts(120), "T2 resolve1 timestamp")

    snap, still_payload = apply_t2(
        t2_stilldown,
        "ticket.still_down",
        "operator_reporter",
        "op-1",
        "Resolved",
        1,
        ts(130),
        label="T2 still_down",
    )
    CHECKS.eq(snap["status"], "Reopened", "T2 still_down status")
    CHECKS.eq(snap["cycle_no"], 2, "T2 still_down cycle_no")
    CHECKS.eq(snap["version"], 4, "T2 still_down version")
    CHECKS.eq(snap["updated_at"], ts(130), "T2 still_down updated_at")
    CHECKS.eq(len(snap["cycles"]), 2, "T2 still_down cycle count")
    CHECKS.eq(
        snap["cycles"][0],
        {
            "cycle_no": 1,
            "opened_at": ts(100),
            "acknowledged_at": ts(110),
            "resolved_at": ts(120),
            "verified_at": None,
            "ended_at": ts(130),
            "ended_reason": "still_down",
        },
        "T2 cycle1 after still_down",
    )
    CHECKS.eq(
        snap["cycles"][1],
        {
            "cycle_no": 2,
            "opened_at": ts(130),
            "acknowledged_at": None,
            "resolved_at": None,
            "verified_at": None,
            "ended_at": None,
            "ended_reason": None,
        },
        "T2 cycle2 opened",
    )
    after_stilldown_snapshot = snap

    rej_resolve_payload = trans_payload(
        t2_rej_resolve,
        "ticket.resolved",
        "supervisor_technician",
        "Reopened",
        2,
        ts(135),
        "sup-1",
    )
    resp = post_transition(tenant_a, factory_a, t2, rej_resolve_payload)
    first_reject_body = assert_error(
        resp, 422, "invalid_transition", "direct Resolve from Reopened"
    )
    CHECKS.ok(
        resp.header("idempotent-replay") is None,
        "first rejected transition has no Idempotent-Replay header",
    )
    details = first_reject_body["error"]["details"]
    CHECKS.eq(details.get("current_status"), "Reopened", "reject current_status detail")
    CHECKS.eq(details.get("current_cycle_no"), 2, "reject current_cycle_no detail")
    CHECKS.eq(details.get("expected_status"), "Reopened", "reject expected_status detail")
    CHECKS.eq(details.get("expected_cycle_no"), 2, "reject expected_cycle_no detail")
    CHECKS.eq(details.get("actor_role"), "supervisor_technician", "reject actor_role detail")
    CHECKS.eq(details.get("event_type"), "ticket.resolved", "reject event_type detail")
    CHECKS.eq(details.get("event_id"), t2_rej_resolve, "reject event_id detail")
    CHECKS.eq(
        psql(
            "SELECT outcome || '|' || error_code || '|' || cycle_no || '|' || "
            "coalesce(reason, 'null') || '|' || (result->'error'->>'code') "
            f"FROM event_ledger WHERE event_id = '{t2_rej_resolve}'"
        ),
        "rejected|invalid_transition|2|null|invalid_transition",
        "rejected transition ledger row",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM projection_outbox "
            f"WHERE event_id = '{t2_rej_resolve}'"
        ),
        "0",
        "rejected transition not outboxed",
    )
    resp = http("GET", ticket_path(tenant_a, factory_a, t2))
    CHECKS.eq(resp.status, 200, "GET T2 after rejected transition")
    CHECKS.eq(resp.json, after_stilldown_snapshot, "rejected transition does not mutate T2")

    resp = post_transition(tenant_a, factory_a, t2, rej_resolve_payload)
    replay_reject_body = assert_error(
        resp, 422, "invalid_transition", "replay rejected transition"
    )
    CHECKS.eq(resp.header("idempotent-replay"), "true", "rejected replay Idempotent-Replay header")
    CHECKS.eq(replay_reject_body, first_reject_body, "rejected replay identical error body")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{t2_rej_resolve}'"),
        "1",
        "rejected replay keeps ledger row count at 1",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM projection_outbox "
            f"WHERE event_id = '{t2_rej_resolve}'"
        ),
        "0",
        "rejected replay adds no outbox row",
    )

    conflict_payload = dict(rej_resolve_payload)
    conflict_payload["actor_id"] = "sup-2"
    conflict_payload["occurred_at"] = ts(136)
    resp = post_transition(tenant_a, factory_a, t2, conflict_payload)
    conflict_body = assert_error(
        resp, 409, "event_id_conflict", "rejected event_id reused with different payload"
    )
    CHECKS.eq(
        conflict_body["error"]["details"].get("event_id"),
        t2_rej_resolve,
        "rejected event_id conflict detail",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{t2_rej_resolve}'"),
        "1",
        "rejected event_id conflict does not duplicate ledger",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM projection_outbox "
            f"WHERE event_id = '{t2_rej_resolve}'"
        ),
        "0",
        "rejected event_id conflict adds no outbox row",
    )

    snap, _ = apply_t2(
        t2_ack2,
        "ticket.acknowledged",
        "supervisor_technician",
        "sup-1",
        "Reopened",
        2,
        ts(140),
        label="T2 ack2",
    )
    CHECKS.eq(snap["status"], "Acknowledged", "T2 ack2 status")
    CHECKS.eq(snap["cycle_no"], 2, "T2 ack2 cycle_no")
    CHECKS.eq(snap["version"], 5, "T2 ack2 version")
    CHECKS.eq(snap["updated_at"], ts(140), "T2 ack2 updated_at")
    CHECKS.eq(snap["cycles"][1]["acknowledged_at"], ts(140), "T2 ack2 timestamp")
    CHECKS.eq(snap["cycles"][1]["resolved_at"], None, "T2 ack2 no resolved_at")
    CHECKS.eq(snap["cycles"][1]["ended_at"], None, "T2 ack2 no ended_at")

    snap, _ = apply_t2(
        t2_resolve2,
        "ticket.resolved",
        "supervisor_technician",
        "sup-1",
        "Acknowledged",
        2,
        ts(150),
        label="T2 resolve2",
    )
    CHECKS.eq(snap["status"], "Resolved", "T2 resolve2 status")
    CHECKS.eq(snap["cycle_no"], 2, "T2 resolve2 cycle_no")
    CHECKS.eq(snap["version"], 6, "T2 resolve2 version")
    CHECKS.eq(snap["updated_at"], ts(150), "T2 resolve2 updated_at")
    CHECKS.eq(snap["cycles"][1]["resolved_at"], ts(150), "T2 resolve2 timestamp")
    CHECKS.eq(snap["cycles"][1]["verified_at"], None, "T2 resolve2 no verified_at")
    CHECKS.eq(snap["cycles"][0]["ended_reason"], "still_down", "T2 cycle1 reason retained")

    snap, _ = apply_t2(
        t2_reopen_fv,
        "ticket.reopened",
        "owner_manager",
        "owner-1",
        "Resolved",
        2,
        ts(160),
        reason="failed_verification",
        label="T2 reopen failed_verification",
    )
    CHECKS.eq(snap["status"], "Reopened", "T2 failed_verification reopen status")
    CHECKS.eq(snap["cycle_no"], 3, "T2 failed_verification reopen cycle_no")
    CHECKS.eq(snap["version"], 7, "T2 failed_verification reopen version")
    CHECKS.eq(snap["updated_at"], ts(160), "T2 failed_verification reopen updated_at")
    CHECKS.eq(len(snap["cycles"]), 3, "T2 failed_verification reopen cycle count")
    CHECKS.eq(snap["cycles"][1]["verified_at"], None, "T2 cycle2 never verified")
    CHECKS.eq(snap["cycles"][1]["ended_at"], ts(160), "T2 cycle2 ended_at")
    CHECKS.eq(
        snap["cycles"][1]["ended_reason"],
        "failed_verification",
        "T2 cycle2 ended_reason",
    )
    CHECKS.eq(
        snap["cycles"][2],
        {
            "cycle_no": 3,
            "opened_at": ts(160),
            "acknowledged_at": None,
            "resolved_at": None,
            "verified_at": None,
            "ended_at": None,
            "ended_reason": None,
        },
        "T2 cycle3 opened",
    )

    snap, _ = apply_t2(
        t2_ack3,
        "ticket.acknowledged",
        "supervisor_technician",
        "sup-1",
        "Reopened",
        3,
        ts(170),
        label="T2 ack3",
    )
    CHECKS.eq(snap["status"], "Acknowledged", "T2 ack3 status")
    CHECKS.eq(snap["version"], 8, "T2 ack3 version")
    CHECKS.eq(snap["updated_at"], ts(170), "T2 ack3 updated_at")
    CHECKS.eq(snap["cycles"][2]["acknowledged_at"], ts(170), "T2 ack3 timestamp")

    snap, _ = apply_t2(
        t2_resolve3,
        "ticket.resolved",
        "supervisor_technician",
        "sup-1",
        "Acknowledged",
        3,
        ts(180),
        label="T2 resolve3",
    )
    CHECKS.eq(snap["status"], "Resolved", "T2 resolve3 status")
    CHECKS.eq(snap["version"], 9, "T2 resolve3 version")
    CHECKS.eq(snap["updated_at"], ts(180), "T2 resolve3 updated_at")
    CHECKS.eq(snap["cycles"][2]["resolved_at"], ts(180), "T2 resolve3 timestamp")
    CHECKS.eq(snap["cycles"][2]["verified_at"], None, "T2 resolve3 no verified_at")
    before_reject_snapshot = snap

    owner_stilldown_payload = trans_payload(
        t2_rej_role_owner,
        "ticket.still_down",
        "owner_manager",
        "Resolved",
        3,
        ts(181),
        "owner-1",
    )
    resp = post_transition(tenant_a, factory_a, t2, owner_stilldown_payload)
    owner_reject_body = assert_error(resp, 403, "role_not_allowed", "owner still_down")
    CHECKS.ok(
        resp.header("idempotent-replay") is None,
        "first role rejection has no Idempotent-Replay header",
    )
    d = owner_reject_body["error"]["details"]
    CHECKS.eq(d.get("current_status"), "Resolved", "owner still_down current_status detail")
    CHECKS.eq(d.get("current_cycle_no"), 3, "owner still_down current_cycle_no detail")
    CHECKS.eq(d.get("expected_cycle_no"), 3, "owner still_down expected_cycle_no detail")
    CHECKS.eq(d.get("actor_role"), "owner_manager", "owner still_down actor_role detail")
    CHECKS.eq(d.get("event_type"), "ticket.still_down", "owner still_down event_type detail")
    CHECKS.eq(d.get("event_id"), t2_rej_role_owner, "owner still_down event_id detail")

    sup_verify_payload = trans_payload(
        t2_rej_role_sup,
        "ticket.verified",
        "supervisor_technician",
        "Resolved",
        3,
        ts(182),
        "sup-1",
    )
    resp = post_transition(tenant_a, factory_a, t2, sup_verify_payload)
    sup_reject_body = assert_error(resp, 403, "role_not_allowed", "supervisor verify")
    CHECKS.ok(
        resp.header("idempotent-replay") is None,
        "first supervisor verify rejection no replay header",
    )
    CHECKS.eq(
        sup_reject_body["error"]["details"].get("actor_role"),
        "supervisor_technician",
        "supervisor verify actor_role detail",
    )
    CHECKS.eq(
        sup_reject_body["error"]["details"].get("event_type"),
        "ticket.verified",
        "supervisor verify event_type detail",
    )

    stale_status_payload = trans_payload(
        t2_rej_stale_status,
        "ticket.resolved",
        "supervisor_technician",
        "Acknowledged",
        3,
        ts(183),
        "sup-1",
    )
    resp = post_transition(tenant_a, factory_a, t2, stale_status_payload)
    stale_status_body = assert_error(
        resp, 409, "stale_ticket_state", "stale expected_status"
    )
    d = stale_status_body["error"]["details"]
    CHECKS.eq(d.get("current_status"), "Resolved", "stale status current_status detail")
    CHECKS.eq(d.get("expected_status"), "Acknowledged", "stale status expected_status detail")
    CHECKS.eq(d.get("current_cycle_no"), 3, "stale status current_cycle_no detail")
    CHECKS.eq(d.get("expected_cycle_no"), 3, "stale status expected_cycle_no detail")

    stale_cycle_payload = trans_payload(
        t2_rej_stale_cycle,
        "ticket.verified",
        "operator_reporter",
        "Resolved",
        2,
        ts(184),
        "op-1",
    )
    resp = post_transition(tenant_a, factory_a, t2, stale_cycle_payload)
    stale_cycle_body = assert_error(
        resp, 409, "stale_ticket_state", "stale expected_cycle_no"
    )
    d = stale_cycle_body["error"]["details"]
    CHECKS.eq(d.get("current_status"), "Resolved", "stale cycle current_status detail")
    CHECKS.eq(d.get("expected_status"), "Resolved", "stale cycle expected_status detail")
    CHECKS.eq(d.get("current_cycle_no"), 3, "stale cycle current_cycle_no detail")
    CHECKS.eq(d.get("expected_cycle_no"), 2, "stale cycle expected_cycle_no detail")

    resp = http("GET", ticket_path(tenant_a, factory_a, t2))
    CHECKS.eq(resp.status, 200, "GET T2 after role/stale rejections")
    CHECKS.eq(resp.json, before_reject_snapshot, "rejected role/stale transitions do not mutate T2")

    resp = post_transition(tenant_a, factory_a, t2, owner_stilldown_payload)
    owner_replay_body = assert_error(
        resp, 403, "role_not_allowed", "replay owner still_down rejection"
    )
    CHECKS.eq(resp.header("idempotent-replay"), "true", "role rejection replay header")
    CHECKS.eq(owner_replay_body, owner_reject_body, "role rejection replay identical body")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{t2_rej_role_owner}'"),
        "1",
        "role rejection replay keeps ledger row count at 1",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM projection_outbox "
            f"WHERE event_id = '{t2_rej_role_owner}'"
        ),
        "0",
        "role rejection replay adds no outbox row",
    )

    snap, _ = apply_t2(
        t2_verify,
        "ticket.verified",
        "owner_manager",
        "owner-1",
        "Resolved",
        3,
        ts(190),
        label="T2 verify by owner",
    )
    CHECKS.eq(snap["status"], "Verified", "T2 verify status")
    CHECKS.eq(snap["cycle_no"], 3, "T2 verify cycle_no")
    CHECKS.eq(snap["version"], 10, "T2 verify version")
    CHECKS.eq(snap["updated_at"], ts(190), "T2 verify updated_at")
    CHECKS.eq(snap["cycles"][2]["verified_at"], ts(190), "T2 verify timestamp")
    CHECKS.eq(snap["cycles"][2]["ended_at"], None, "T2 verify no ended_at")
    CHECKS.eq(snap["cycles"][2]["ended_reason"], None, "T2 verify no ended_reason")

    snap, _ = apply_t2(
        t2_reopen_rec,
        "ticket.reopened",
        "owner_manager",
        "owner-1",
        "Verified",
        3,
        ts(200),
        reason="recurrence",
        label="T2 reopen recurrence",
    )
    expected_t2_final = {
        "id": t2,
        "tenant_id": tenant_a,
        "factory_id": factory_a,
        "asset_id": asset_a,
        "status": "Reopened",
        "cycle_no": 4,
        "version": 11,
        "created_at": ts(100),
        "updated_at": ts(200),
        "cycles": [
            {
                "cycle_no": 1,
                "opened_at": ts(100),
                "acknowledged_at": ts(110),
                "resolved_at": ts(120),
                "verified_at": None,
                "ended_at": ts(130),
                "ended_reason": "still_down",
            },
            {
                "cycle_no": 2,
                "opened_at": ts(130),
                "acknowledged_at": ts(140),
                "resolved_at": ts(150),
                "verified_at": None,
                "ended_at": ts(160),
                "ended_reason": "failed_verification",
            },
            {
                "cycle_no": 3,
                "opened_at": ts(160),
                "acknowledged_at": ts(170),
                "resolved_at": ts(180),
                "verified_at": ts(190),
                "ended_at": ts(200),
                "ended_reason": "recurrence",
            },
            {
                "cycle_no": 4,
                "opened_at": ts(200),
                "acknowledged_at": None,
                "resolved_at": None,
                "verified_at": None,
                "ended_at": None,
                "ended_reason": None,
            },
        ],
    }
    CHECKS.eq(snap, expected_t2_final, "T2 final snapshot after recurrence reopen")
    t2_final_snapshot = snap
    resp = http("GET", ticket_path(tenant_a, factory_a, t2))
    CHECKS.eq(resp.status, 200, "GET T2 final status")
    CHECKS.eq(resp.json, expected_t2_final, "GET T2 matches final snapshot")
    CHECKS.eq(
        psql(
            "SELECT status || '|' || cycle_no || '|' || version "
            f"FROM tickets WHERE id = '{t2}'"
        ),
        "Reopened|4|11",
        "T2 ticket row final state",
    )

    # ------------------------------------------------------------------ 6
    section("6. Tenant/factory scoping and 404 behavior")
    for label, path in [
        ("GET T2 wrong tenant", ticket_path(tenant_b, factory_b, t2)),
        ("GET T2 wrong factory", ticket_path(tenant_a, factory_b, t2)),
        ("GET T2 unknown ticket", ticket_path(tenant_a, factory_a, str(uuid.uuid4()))),
        ("timeline T2 wrong tenant", timeline_path(tenant_b, factory_b, t2)),
        ("timeline T2 wrong factory", timeline_path(tenant_a, factory_b, t2)),
        ("timeline unknown ticket", timeline_path(tenant_a, factory_a, str(uuid.uuid4()))),
    ]:
        resp = http("GET", path)
        assert_error(resp, 404, "not_found", label)

    for label, tenant_id, factory_id, event_id in [
        ("transition wrong tenant", tenant_b, factory_b, f"{prefix}-scope-wrong-tenant"),
        ("transition wrong factory", tenant_a, factory_b, f"{prefix}-scope-wrong-factory"),
    ]:
        payload = trans_payload(
            event_id,
            "ticket.acknowledged",
            "supervisor_technician",
            "Reopened",
            4,
            ts(201),
            "sup-1",
        )
        resp = post_transition(tenant_id, factory_id, t2, payload)
        assert_error(resp, 404, "not_found", label)
        CHECKS.eq(
            psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{event_id}'"),
            "0",
            f"{label} not ledgered",
        )
        CHECKS.eq(
            psql(f"SELECT count(*) FROM projection_outbox WHERE event_id = '{event_id}'"),
            "0",
            f"{label} not outboxed",
        )

    assert_error(
        http("GET", ticket_path(tenant_a, factory_a, "not-a-uuid")),
        400,
        "invalid_request",
        "GET ticket malformed UUID path",
    )
    assert_error(
        http(
            "GET",
            f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets/not-a-uuid/timeline",
        ),
        400,
        "invalid_request",
        "GET timeline malformed ticket UUID",
    )
    assert_error(http("GET", "/v1/does-not-exist"), 404, "not_found", "unknown route JSON 404")
    assert_error(http("GET", "/"), 404, "not_found", "root route JSON 404")
    resp = http("GET", ticket_path(tenant_a, factory_a, t2))
    CHECKS.eq(resp.status, 200, "GET T2 after scope probes")
    CHECKS.eq(resp.json, t2_final_snapshot, "scope probes do not mutate T2")

    # ------------------------------------------------------------------ 7
    section("7. PostgreSQL invariants via psql")
    t2_applied_events = [
        t2_create_event,
        t2_ack1,
        t2_resolve1,
        t2_stilldown,
        t2_ack2,
        t2_resolve2,
        t2_reopen_fv,
        t2_ack3,
        t2_resolve3,
        t2_verify,
        t2_reopen_rec,
    ]
    t2_rejected_events = [
        t2_rej_resolve,
        t2_rej_role_owner,
        t2_rej_role_sup,
        t2_rej_stale_status,
        t2_rej_stale_cycle,
    ]
    rejected_sql = ", ".join(f"'{event_id}'" for event_id in t2_rejected_events)

    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id LIKE '{prefix}-t2-%'"),
        "16",
        "T2 ledger total rows",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE event_id LIKE '{prefix}-t2-%' AND outcome = 'applied'"
        ),
        "11",
        "T2 applied ledger rows",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE event_id LIKE '{prefix}-t2-%' AND outcome = 'rejected'"
        ),
        "5",
        "T2 rejected ledger rows",
    )
    CHECKS.eq(
        psql(
            "SELECT string_agg(error_code || '=' || cnt, ',' ORDER BY error_code) FROM "
            "(SELECT error_code, count(*)::text AS cnt FROM event_ledger "
            f"WHERE event_id LIKE '{prefix}-t2-%' AND outcome = 'rejected' "
            "GROUP BY error_code) s"
        ),
        "invalid_transition=1,role_not_allowed=2,stale_ticket_state=2",
        "T2 rejected error code distribution",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE event_id LIKE '{prefix}-t2-%' AND outcome = 'applied' "
            "AND error_code IS NULL AND result->>'outcome' = 'applied' "
            "AND result ? 'ticket' AND NOT (result ? 'replayed')"
        ),
        "11",
        "T2 applied ledger row invariants",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE event_id LIKE '{prefix}-t2-%' AND outcome = 'rejected' "
            "AND error_code IS NOT NULL AND result ? 'error' "
            "AND result->'error'->>'code' = error_code AND NOT (result ? 'replayed')"
        ),
        "5",
        "T2 rejected ledger row invariants",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE event_id LIKE '{prefix}-t2-%' AND "
            "((outcome = 'applied' AND error_code IS NOT NULL) OR "
            "(outcome = 'rejected' AND error_code IS NULL))"
        ),
        "0",
        "T2 ledger outcome/error_code consistency",
    )
    CHECKS.eq(
        psql(
            f"SELECT count(*) FROM event_ledger WHERE event_id LIKE '{prefix}-%' "
            "AND result ? 'replayed'"
        ),
        "0",
        "no ledger result stores replayed field",
    )
    CHECKS.eq(
        psql(
            f"SELECT count(*) FROM event_ledger WHERE event_id LIKE '{prefix}-%' "
            "AND payload_digest !~ '^[0-9a-f]{64}$'"
        ),
        "0",
        "all ledger digests are 64 lowercase hex chars",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE event_id LIKE '{prefix}-t1-%' AND outcome = 'applied'"
        ),
        "4",
        "T1 applied ledger rows",
    )

    def ledger_summary(event_id: str) -> str:
        return psql(
            "SELECT outcome || '|' || coalesce(error_code, 'null') || '|' || cycle_no "
            "|| '|' || coalesce(reason, 'null') FROM event_ledger "
            f"WHERE event_id = '{event_id}'"
        )

    CHECKS.eq(ledger_summary(t2_stilldown), "applied|null|2|still_down", "still_down ledger row")
    CHECKS.eq(
        ledger_summary(t2_reopen_fv),
        "applied|null|3|failed_verification",
        "failed_verification ledger row",
    )
    CHECKS.eq(
        ledger_summary(t2_reopen_rec),
        "applied|null|4|recurrence",
        "recurrence ledger row",
    )
    CHECKS.eq(ledger_summary(t2_verify), "applied|null|3|null", "verify ledger row")
    CHECKS.eq(
        ledger_summary(t2_rej_resolve),
        "rejected|invalid_transition|2|null",
        "rejected resolve ledger row",
    )
    CHECKS.eq(
        ledger_summary(t2_rej_role_owner),
        "rejected|role_not_allowed|3|null",
        "role rejection ledger row",
    )
    CHECKS.eq(
        ledger_summary(t2_rej_stale_cycle),
        "rejected|stale_ticket_state|3|null",
        "stale rejection ledger row",
    )

    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id LIKE '{prefix}-t2-%'"),
        "11",
        "T2 outbox rows",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id LIKE '{prefix}-t1-%'"),
        "4",
        "T1 outbox rows",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id IN ({rejected_sql})"),
        "0",
        "no outbox rows for rejected transitions",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM projection_outbox o JOIN event_ledger l "
            "ON l.event_id = o.event_id "
            f"WHERE o.event_id LIKE '{prefix}-t2-%' "
            "AND (o.payload->>'cycle_no')::int = l.cycle_no "
            "AND o.payload->>'event_id' = o.event_id"
        ),
        "11",
        "outbox cycle_no/event_id matches ledger",
    )

    def outbox_summary(event_id: str) -> str:
        return psql(
            "SELECT coalesce(payload->>'cycle_no', '?') || '|' || "
            "coalesce(payload->>'reason', 'null') || '|' || "
            "coalesce(payload->>'event_type', '?') FROM projection_outbox "
            f"WHERE event_id = '{event_id}'"
        )

    CHECKS.eq(outbox_summary(t2_create_event), "1|null|ticket.created", "creation outbox payload")
    CHECKS.eq(
        outbox_summary(t2_stilldown),
        "2|still_down|ticket.still_down",
        "still_down outbox payload",
    )
    CHECKS.eq(
        outbox_summary(t2_reopen_rec),
        "4|recurrence|ticket.reopened",
        "recurrence outbox payload",
    )

    def bool_expr(column: str) -> str:
        return f"CASE WHEN {column} IS NOT NULL THEN 't' ELSE 'f' END"

    cycle_sql = (
        "SELECT string_agg(cycle_no || '|' || coalesce(ended_reason, 'null') || '|' || "
        + bool_expr("acknowledged_at")
        + " || '|' || "
        + bool_expr("resolved_at")
        + " || '|' || "
        + bool_expr("verified_at")
        + " || '|' || "
        + bool_expr("ended_at")
        + ", ';' ORDER BY cycle_no) FROM ticket_cycles "
        + f"WHERE ticket_id = '{t2}'"
    )
    CHECKS.eq(
        psql(cycle_sql),
        "1|still_down|t|t|f|t;2|failed_verification|t|t|f|t;"
        "3|recurrence|t|t|t|t;4|null|f|f|f|f",
        "T2 cycle shapes",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM ticket_cycles WHERE ticket_id = '{t2}'"),
        "4",
        "T2 cycle row count",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM ticket_cycles WHERE ticket_id = '{t1}'"),
        "1",
        "T1 cycle row count",
    )
    ts_expr = "to_char({col} AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')"
    CHECKS.eq(
        psql(
            f"SELECT {ts_expr.format(col='verified_at')} || '|' || "
            f"{ts_expr.format(col='ended_at')} FROM ticket_cycles "
            f"WHERE ticket_id = '{t2}' AND cycle_no = 3"
        ),
        f"{ts(190)}|{ts(200)}",
        "cycle3 verified/ended timestamps in postgres",
    )
    CHECKS.eq(
        psql(
            f"SELECT {ts_expr.format(col='ended_at')} FROM ticket_cycles "
            f"WHERE ticket_id = '{t2}' AND cycle_no = 1"
        ),
        ts(130),
        "cycle1 ended timestamp in postgres",
    )
    CHECKS.eq(
        psql(
            f"SELECT {ts_expr.format(col='opened_at')} FROM ticket_cycles "
            f"WHERE ticket_id = '{t2}' AND cycle_no = 4"
        ),
        ts(200),
        "cycle4 opened timestamp in postgres",
    )
    CHECKS.eq(
        psql("SELECT count(*) FROM _sqlx_migrations WHERE success = false"),
        "0",
        "no failed migrations",
    )
    CHECKS.ok(
        int(psql("SELECT count(*) FROM _sqlx_migrations")) >= 1,
        "at least one migration applied",
    )

    # ------------------------------------------------------------------ 8
    section("8. MongoDB timeline projection")
    t1_resolve_event = f"{prefix}-t1-resolve"
    t1_verify_event = f"{prefix}-t1-verify"
    t1_expected_events = [
        (t1_create_event, "ticket.created", 1, "op-1", "operator_reporter", None, ts(0)),
        (t1_ack_event, "ticket.acknowledged", 1, "sup-1", "supervisor_technician", None, ts(10)),
        (t1_resolve_event, "ticket.resolved", 1, "sup-1", "supervisor_technician", None, ts(20)),
        (t1_verify_event, "ticket.verified", 1, "op-1", "operator_reporter", None, ts(30)),
    ]
    t2_expected_events = [
        (t2_create_event, "ticket.created", 1, "op-1", "operator_reporter", None, ts(100)),
        (t2_ack1, "ticket.acknowledged", 1, "sup-1", "supervisor_technician", None, ts(110)),
        (t2_resolve1, "ticket.resolved", 1, "sup-1", "supervisor_technician", None, ts(120)),
        (
            t2_stilldown,
            "ticket.still_down",
            2,
            "op-1",
            "operator_reporter",
            "still_down",
            ts(130),
        ),
        (t2_ack2, "ticket.acknowledged", 2, "sup-1", "supervisor_technician", None, ts(140)),
        (t2_resolve2, "ticket.resolved", 2, "sup-1", "supervisor_technician", None, ts(150)),
        (
            t2_reopen_fv,
            "ticket.reopened",
            3,
            "owner-1",
            "owner_manager",
            "failed_verification",
            ts(160),
        ),
        (t2_ack3, "ticket.acknowledged", 3, "sup-1", "supervisor_technician", None, ts(170)),
        (t2_resolve3, "ticket.resolved", 3, "sup-1", "supervisor_technician", None, ts(180)),
        (t2_verify, "ticket.verified", 3, "owner-1", "owner_manager", None, ts(190)),
        (
            t2_reopen_rec,
            "ticket.reopened",
            4,
            "owner-1",
            "owner_manager",
            "recurrence",
            ts(200),
        ),
    ]

    def check_timeline(events, expected, tenant_id, factory_id, ticket_id, label):
        CHECKS.eq(len(events), len(expected), f"{label}: event count")
        keys = [(event.get("occurred_at"), event.get("event_id")) for event in events]
        CHECKS.eq(keys, sorted(keys), f"{label}: sorted by occurred_at then event_id")
        for index, (event, exp) in enumerate(zip(events, expected)):
            event_id, event_type, cycle_no, actor_id, role, reason, occurred = exp
            tag = f"{label}[{index}]"
            CHECKS.eq(event.get("event_id"), event_id, f"{tag} event_id")
            CHECKS.eq(event.get("tenant_id"), tenant_id, f"{tag} tenant_id")
            CHECKS.eq(event.get("factory_id"), factory_id, f"{tag} factory_id")
            CHECKS.eq(event.get("ticket_id"), ticket_id, f"{tag} ticket_id")
            CHECKS.eq(event.get("cycle_no"), cycle_no, f"{tag} cycle_no")
            CHECKS.eq(event.get("event_type"), event_type, f"{tag} event_type")
            CHECKS.eq(event.get("actor_id"), actor_id, f"{tag} actor_id")
            CHECKS.eq(event.get("actor_role"), role, f"{tag} actor_role")
            CHECKS.eq(event.get("reason"), reason, f"{tag} reason")
            CHECKS.eq(event.get("occurred_at"), occurred, f"{tag} occurred_at")
            CHECKS.eq(event.get("schema_version"), 1, f"{tag} schema_version")
            CHECKS.eq(event.get("derived"), True, f"{tag} derived")
            recorded = event.get("recorded_at")
            CHECKS.ok(
                isinstance(recorded, str) and recorded.endswith("Z"),
                f"{tag} recorded_at is RFC3339 UTC Z",
            )

    timeline_t1 = wait_timeline(tenant_a, factory_a, t1, t1_expected_events, timeout=30.0)
    CHECKS.eq(timeline_t1.get("ticket_id"), t1, "T1 timeline ticket_id")
    CHECKS.eq(timeline_t1.get("derived"), True, "T1 timeline derived flag")
    t1_timeline_events = timeline_t1["events"]
    check_timeline(
        t1_timeline_events, t1_expected_events, tenant_a, factory_a, t1, "T1 timeline"
    )
    CHECKS.eq(
        t1_timeline_events[0].get("source_submission_id"),
        f"odk-sub-{rid}",
        "T1 timeline create source_submission_id",
    )
    CHECKS.eq(
        t1_timeline_events[0].get("source_form_version"),
        "form-v1",
        "T1 timeline create source_form_version",
    )
    for event in t1_timeline_events[1:]:
        CHECKS.eq(event.get("source_submission_id"), None, "T1 non-create source_submission_id null")
        CHECKS.eq(event.get("source_form_version"), None, "T1 non-create source_form_version null")

    timeline_t2 = wait_timeline(tenant_a, factory_a, t2, t2_expected_events, timeout=30.0)
    CHECKS.eq(timeline_t2.get("ticket_id"), t2, "T2 timeline ticket_id")
    CHECKS.eq(timeline_t2.get("derived"), True, "T2 timeline derived flag")
    t2_timeline_events = timeline_t2["events"]
    check_timeline(
        t2_timeline_events, t2_expected_events, tenant_a, factory_a, t2, "T2 timeline"
    )
    t2_timeline_ids = [event["event_id"] for event in t2_timeline_events]
    CHECKS.eq(
        t2_timeline_ids, [exp[0] for exp in t2_expected_events], "T2 timeline exactly once in order"
    )
    CHECKS.eq(
        set(t2_timeline_ids) & set(t2_rejected_events),
        set(),
        "T2 timeline excludes rejected event IDs",
    )
    for event in t2_timeline_events:
        CHECKS.eq(event.get("source_submission_id"), None, "T2 source_submission_id null")
        CHECKS.eq(event.get("source_form_version"), None, "T2 source_form_version null")

    # Replaying applied events must not mutate canonical state or duplicate timeline rows.
    resp = post_transition(tenant_a, factory_a, t2, still_payload)
    replay_still = assert_applied(resp, 200, t2_stilldown, True, "replay T2 still_down")
    CHECKS.eq(
        replay_still["ticket"],
        after_stilldown_snapshot,
        "still_down replay returns original Reopened cycle-2 snapshot",
    )
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_a}/factories/{factory_a}/tickets",
        t1_create_payload,
    )
    replay_create = assert_applied(resp, 200, t1_create_event, True, "replay T1 creation")
    CHECKS.eq(
        replay_create["ticket"],
        expected_t1_snapshot,
        "T1 creation replay returns original snapshot",
    )
    time.sleep(1.2)
    resp = http("GET", timeline_path(tenant_a, factory_a, t2))
    CHECKS.eq(resp.status, 200, "GET T2 timeline after replays")
    CHECKS.eq(
        [event["event_id"] for event in resp.json.get("events", [])],
        t2_timeline_ids,
        "replaying events adds no timeline duplicates",
    )
    resp = http("GET", ticket_path(tenant_a, factory_a, t2))
    CHECKS.eq(resp.status, 200, "GET T2 after replays")
    CHECKS.eq(resp.json, t2_final_snapshot, "T2 canonical state unchanged by replays")

    wait_pending_zero(prefix, timeout=30.0)
    CHECKS.eq(
        psql(
            f"SELECT count(*) FROM projection_outbox WHERE event_id LIKE '{prefix}-%'"
        ),
        "15",
        "outbox contains only the 15 applied events",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM projection_outbox "
            f"WHERE event_id LIKE '{prefix}-%' AND processed_at IS NOT NULL"
        ),
        "15",
        "all 15 outbox rows processed",
    )

    mongo_t2 = mongo_json(
        'const docs = db.ticket_events.find({ticket_id: "'
        + t2
        + '"}, {_id: 1, event_id: 1, derived: 1, cycle_no: 1, reason: 1, '
        "occurred_at: 1, recorded_at: 1, schema_version: 1}).toArray(); "
        "return {count: docs.length, docs: docs, "
        "all_dates: docs.every(d => d.occurred_at instanceof Date && "
        "d.recorded_at instanceof Date)};"
    )
    CHECKS.eq(mongo_t2.get("count"), 11, "mongo T2 document count")
    CHECKS.eq(mongo_t2.get("all_dates"), True, "mongo T2 timestamps stored as BSON dates")
    mongo_t2_docs = mongo_t2.get("docs", [])
    CHECKS.eq(
        {doc.get("_id") for doc in mongo_t2_docs},
        set(t2_applied_events),
        "mongo T2 _id set equals applied event IDs",
    )
    mongo_t2_by_id = {doc["_id"]: doc for doc in mongo_t2_docs}
    for event_id, event_type, cycle_no, _actor, _role, reason, _occurred in t2_expected_events:
        doc = mongo_t2_by_id[event_id]
        CHECKS.eq(doc.get("event_id"), event_id, "mongo T2 event_id equals _id")
        CHECKS.eq(doc.get("derived"), True, "mongo T2 derived true")
        CHECKS.eq(doc.get("cycle_no"), cycle_no, "mongo T2 cycle_no")
        CHECKS.eq(doc.get("reason"), reason, "mongo T2 reason")
        CHECKS.eq(doc.get("schema_version"), 1, "mongo T2 schema_version")

    mongo_t1 = mongo_json(
        'const docs = db.ticket_events.find({ticket_id: "'
        + t1
        + '"}, {_id: 1, event_id: 1, derived: 1}).toArray(); '
        "return {count: docs.length, docs: docs, "
        "all_derived: docs.every(d => d.derived === true && d._id === d.event_id)};"
    )
    CHECKS.eq(mongo_t1.get("count"), 4, "mongo T1 document count")
    CHECKS.eq(mongo_t1.get("all_derived"), True, "mongo T1 all derived with _id == event_id")
    CHECKS.eq(
        {doc["_id"] for doc in mongo_t1.get("docs", [])},
        {exp[0] for exp in t1_expected_events},
        "mongo T1 _id set equals applied event IDs",
    )
    mongo_rejected = mongo_json(
        "return {count: db.ticket_events.countDocuments({_id: {$in: "
        + json.dumps(t2_rejected_events)
        + "}})};"
    )
    CHECKS.eq(mongo_rejected.get("count"), 0, "mongo contains no rejected event documents")

    # ------------------------------------------------------------------ 9
    section("9. Redis rate limiting")
    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant Rate {rid}"))
    CHECKS.eq(resp.status, 201, "create rate-limit tenant status")
    tenant_rl = resp.json["id"]
    rl_path = ticket_path(tenant_rl, str(uuid.uuid4()), str(uuid.uuid4()))
    CHECKS.ok(RATE_LIMIT >= 1, "FB_RATE_LIMIT_PER_MINUTE must be positive")
    limited = None
    for _attempt in range(2):
        sec = time.time() % 60.0
        if sec > 35.0:
            time.sleep(61.0 - sec)
        non_limited = 0
        for _ in range(RATE_LIMIT):
            resp = http("GET", rl_path, timeout=5.0)
            if resp.status == 429:
                limited = resp
                break
            if resp.status != 404:
                raise AssertionError(
                    f"rate-limit probe expected 404, got {resp.status}: {resp.text()[:200]}"
                )
            non_limited += 1
        if limited is None:
            resp = http("GET", rl_path, timeout=5.0)
            if resp.status == 429:
                limited = resp
            elif resp.status == 404:
                time.sleep(max(1.0, 61.0 - (time.time() % 60.0)))
                continue
            else:
                raise AssertionError(
                    f"rate-limit probe unexpected status {resp.status}: {resp.text()[:200]}"
                )
        break
    CHECKS.ok(limited is not None, "rate limit eventually returned 429")
    limited_body = assert_error(limited, 429, "rate_limited", "rate limit exceeded")
    retry_after = limited_body["error"]["details"].get("retry_after_seconds")
    CHECKS.ok(
        isinstance(retry_after, int) and 1 <= retry_after <= 60,
        "retry_after_seconds is an integer in 1..=60",
    )
    CHECKS.eq(
        limited.header("retry-after"),
        str(retry_after),
        "Retry-After header matches details.retry_after_seconds",
    )
    resp = http("GET", "/healthz")
    CHECKS.eq(resp.status, 200, "GET /healthz bypasses rate limit")
    resp = http("GET", "/readyz")
    CHECKS.eq(resp.status, 200, "GET /readyz bypasses rate limit")
    CHECKS.eq(resp.json.get("status"), "ok", "/readyz ok after rate limit")

    # ------------------------------------------------------------------ 10
    section("10. Resilience: Redis fail-open and MongoDB outage catch-up")
    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant R {rid}"))
    CHECKS.eq(resp.status, 201, "create tenant R status")
    tenant_r = resp.json["id"]
    resp = http("POST", f"/v1/tenants/{tenant_r}/factories", factory_payload(f"Factory R {rid}"))
    CHECKS.eq(resp.status, 201, "create factory R status")
    factory_r = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_r}/factories/{factory_r}/assets",
        asset_payload(f"Asset R {rid}", f"QR-R-{rid}"),
    )
    CHECKS.eq(resp.status, 201, "create asset R status")
    asset_r = resp.json["id"]

    t3_create_event = f"{prefix}-t3-create"
    t3_ack_event = f"{prefix}-t3-ack"
    t3_resolve_event = f"{prefix}-t3-resolve"
    t3_utc = BASE_TIME + timedelta(seconds=300)
    t3_ist_input = (t3_utc + timedelta(hours=5, minutes=30)).strftime(
        "%Y-%m-%dT%H:%M:%S+05:30"
    )

    stop = compose("stop", "redis")
    if stop.returncode != 0:
        raise RuntimeError(f"docker compose stop redis failed: {stop.stderr}")
    try:
        health = wait_ready(
            lambda body: body.get("status") == "degraded"
            and body.get("components", {}).get("redis") == "unavailable",
            timeout=15.0,
        )
        CHECKS.eq(health.get("status"), "degraded", "readyz degraded with redis down")
        CHECKS.eq(
            health.get("components"),
            {
                "engine": "ok",
                "postgres": "ok",
                "redis": "unavailable",
                "mongo": "ok",
            },
            "readyz components with redis down",
        )
        CHECKS.eq(health.get("engine_abi_version"), 1, "readyz abi version with redis down")

        resp = http("GET", ticket_path(tenant_a, factory_a, t2), timeout=10.0)
        CHECKS.eq(resp.status, 200, "GET canonical ticket while redis down")
        CHECKS.eq(resp.json, t2_final_snapshot, "canonical ticket intact while redis down")

        resp = http(
            "POST",
            f"/v1/tenants/{tenant_r}/factories/{factory_r}/tickets",
            ticket_payload(
                t3_create_event,
                asset_r,
                "operator_reporter",
                t3_ist_input,
                "op-r",
            ),
            timeout=10.0,
        )
        body = assert_applied(resp, 201, t3_create_event, False, "create T3 while redis down")
        t3 = body["ticket"]["id"]
        CHECKS.eq(
            body["ticket"]["created_at"],
            ts(300),
            "T3 occurred_at offset normalized to UTC in created_at",
        )
        CHECKS.eq(body["ticket"]["updated_at"], ts(300), "T3 updated_at normalized UTC")
        CHECKS.eq(
            body["ticket"]["cycles"][0]["opened_at"],
            ts(300),
            "T3 cycle opened_at normalized UTC",
        )
        CHECKS.eq(body["ticket"]["status"], "New", "T3 status while redis down")
        CHECKS.eq(body["ticket"]["version"], 1, "T3 version while redis down")

        resp = post_transition(
            tenant_r,
            factory_r,
            t3,
            trans_payload(
                t3_ack_event,
                "ticket.acknowledged",
                "supervisor_technician",
                "New",
                1,
                ts(310),
                "sup-r",
            ),
            timeout=10.0,
        )
        body = assert_applied(resp, 200, t3_ack_event, False, "ack T3 while redis down")
        CHECKS.eq(body["ticket"]["status"], "Acknowledged", "T3 ack status while redis down")
        CHECKS.eq(body["ticket"]["version"], 2, "T3 ack version while redis down")
        CHECKS.eq(
            body["ticket"]["cycles"][0]["acknowledged_at"],
            ts(310),
            "T3 ack timestamp while redis down",
        )
        resp = http("GET", "/healthz")
        CHECKS.eq(resp.status, 200, "healthz unaffected by redis down")
    finally:
        start = compose("start", "redis")
        if start.returncode != 0:
            print(f"WARN: docker compose start redis failed: {start.stderr}", flush=True)
        else:
            try:
                wait_ready(lambda body: body.get("status") == "ok", timeout=45.0)
            except Exception as exc:
                print(f"WARN: readyz not ok after redis restart: {exc}", flush=True)

    health = wait_ready(lambda body: body.get("status") == "ok", timeout=20.0)
    CHECKS.eq(health.get("status"), "ok", "readyz ok after redis restart")

    t3_baseline = wait_timeline(
        tenant_r,
        factory_r,
        t3,
        [t3_create_event, t3_ack_event],
        timeout=20.0,
    )
    CHECKS.eq(
        [event["event_id"] for event in t3_baseline["events"]],
        [t3_create_event, t3_ack_event],
        "T3 initial timeline projected before mongo outage",
    )
    wait_pending_zero(f"{prefix}-t3", timeout=15.0)

    stop = compose("stop", "mongo")
    if stop.returncode != 0:
        raise RuntimeError(f"docker compose stop mongo failed: {stop.stderr}")
    try:
        health = wait_ready(
            lambda body: body.get("status") == "degraded"
            and body.get("components", {}).get("mongo") == "unavailable",
            timeout=15.0,
        )
        CHECKS.eq(health.get("status"), "degraded", "readyz degraded with mongo down")
        CHECKS.eq(
            health.get("components"),
            {
                "engine": "ok",
                "postgres": "ok",
                "redis": "ok",
                "mongo": "unavailable",
            },
            "readyz components with mongo down",
        )
        resp = http("GET", ticket_path(tenant_a, factory_a, t2), timeout=10.0)
        CHECKS.eq(resp.status, 200, "GET canonical ticket while mongo down")
        CHECKS.eq(resp.json, t2_final_snapshot, "canonical ticket intact while mongo down")
        resp = http("GET", timeline_path(tenant_a, factory_a, t2), timeout=25.0)
        timeline_error = assert_error(
            resp, 503, "dependency_unavailable", "timeline while mongo down"
        )
        CHECKS.eq(
            timeline_error["error"]["details"].get("component"),
            "mongo",
            "timeline dependency_unavailable component is mongo",
        )

        # Create one pending outbox row and corrupt its payload while Mongo is
        # down, so recovery must isolate this poison row from valid pending rows.
        poison_event = f"{prefix}-poison-create"
        resp = http(
            "POST",
            f"/v1/tenants/{tenant_r}/factories/{factory_r}/tickets",
            ticket_payload(poison_event, asset_r, "operator_reporter", ts(330), "op-r"),
            timeout=10.0,
        )
        body = assert_applied(resp, 201, poison_event, False, "create poison-row ticket while mongo down")
        poison_ticket = body["ticket"]["id"]
        poison_original_payload = psql(
            "SELECT payload::text FROM projection_outbox "
            f"WHERE event_id = '{poison_event}'"
        )
        CHECKS.ok(
            psql(
                "SELECT count(*) FROM projection_outbox "
                f"WHERE event_id = '{poison_event}' AND processed_at IS NULL"
            )
            == "1",
            "poison outbox row pending while mongo down",
        )
        poison_corrupt_payload = json.dumps({"event_id": poison_event, "corrupt": True})
        psql(
            "UPDATE projection_outbox SET payload = '"
            + poison_corrupt_payload.replace("'", "''")
            + f"'::jsonb WHERE event_id = '{poison_event}'"
        )

        resp = post_transition(
            tenant_r,
            factory_r,
            t3,
            trans_payload(
                t3_resolve_event,
                "ticket.resolved",
                "supervisor_technician",
                "Acknowledged",
                1,
                ts(320),
                "sup-r",
            ),
            timeout=10.0,
        )
        body = assert_applied(resp, 200, t3_resolve_event, False, "resolve T3 while mongo down")
        t3_resolved_snapshot = body["ticket"]
        CHECKS.eq(t3_resolved_snapshot["status"], "Resolved", "T3 resolve status while mongo down")
        CHECKS.eq(t3_resolved_snapshot["version"], 3, "T3 resolve version while mongo down")
        CHECKS.eq(
            t3_resolved_snapshot["cycles"][0]["resolved_at"],
            ts(320),
            "T3 resolve timestamp while mongo down",
        )
        CHECKS.eq(
            psql(
                "SELECT count(*) FROM projection_outbox "
                f"WHERE event_id LIKE '{prefix}-t3-%' AND processed_at IS NULL"
            ),
            "1",
            "T3 resolve outbox row remains pending while mongo down",
        )
        CHECKS.eq(
            psql(
                "SELECT count(*) FROM projection_outbox WHERE processed_at IS NULL "
                f"AND event_id IN ('{poison_event}', '{t3_resolve_event}')"
            ),
            "2",
            "poison and T3 resolve outbox rows both pending while mongo down",
        )
        resp = http("GET", "/healthz")
        CHECKS.eq(resp.status, 200, "healthz unaffected by mongo down")
    finally:
        start = compose("start", "mongo")
        if start.returncode != 0:
            print(f"WARN: docker compose start mongo failed: {start.stderr}", flush=True)
        else:
            try:
                wait_ready(lambda body: body.get("status") == "ok", timeout=60.0)
            except Exception as exc:
                print(f"WARN: readyz not ok after mongo restart: {exc}", flush=True)

    health = wait_ready(lambda body: body.get("status") == "ok", timeout=60.0)
    CHECKS.eq(health.get("status"), "ok", "readyz ok after mongo restart")
    t3_expected_events = [
        (t3_create_event, "ticket.created", 1, "op-r", "operator_reporter", None, ts(300)),
        (t3_ack_event, "ticket.acknowledged", 1, "sup-r", "supervisor_technician", None, ts(310)),
        (t3_resolve_event, "ticket.resolved", 1, "sup-r", "supervisor_technician", None, ts(320)),
    ]
    timeline_t3 = wait_timeline(
        tenant_r, factory_r, t3, t3_expected_events, timeout=45.0, interval=0.6
    )
    CHECKS.eq(timeline_t3.get("ticket_id"), t3, "T3 timeline ticket_id")
    CHECKS.eq(timeline_t3.get("derived"), True, "T3 timeline derived flag")
    check_timeline(
        timeline_t3["events"], t3_expected_events, tenant_r, factory_r, t3, "T3 timeline"
    )
    CHECKS.eq(
        [event["event_id"] for event in timeline_t3["events"]],
        [exp[0] for exp in t3_expected_events],
        "T3 timeline catches up exactly once after mongo restart",
    )
    wait_pending_zero(f"{prefix}-t3", timeout=15.0)
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM projection_outbox "
            f"WHERE event_id LIKE '{prefix}-t3-%' AND processed_at IS NULL"
        ),
        "0",
        "T3 outbox fully processed after mongo catch-up",
    )
    resp = http("GET", ticket_path(tenant_r, factory_r, t3))
    CHECKS.eq(resp.status, 200, "GET T3 after mongo catch-up")
    CHECKS.eq(resp.json, t3_resolved_snapshot, "T3 canonical snapshot preserved after catch-up")

    # The poison row must have failed alone: attempts incremented, a sanitized
    # short last_error recorded, processed_at still NULL, while T3 succeeded.
    poison_deadline = time.time() + 20.0
    poison_state = ""
    while time.time() < poison_deadline:
        poison_state = psql(
            "SELECT attempts || '|' || coalesce(last_error, 'null') || '|' || "
            "CASE WHEN processed_at IS NULL THEN 'pending' ELSE 'done' END "
            f"FROM projection_outbox WHERE event_id = '{poison_event}'"
        )
        parts = poison_state.split("|")
        if (
            len(parts) == 3
            and parts[1] == "invalid_payload"
            and parts[2] == "pending"
            and parts[0].isdigit()
            and int(parts[0]) >= 1
        ):
            break
        time.sleep(0.3)
    parts = poison_state.split("|")
    CHECKS.eq(len(parts), 3, "poison outbox state shape attempts|last_error|state")
    CHECKS.ok(parts[0].isdigit() and int(parts[0]) >= 1, "poison outbox attempts incremented")
    CHECKS.eq(parts[1], "invalid_payload", "poison outbox last_error is sanitized category")
    CHECKS.ok(len(parts[1]) <= 300, "poison outbox last_error length <= 300")
    CHECKS.ok(
        "mongodb://" not in parts[1] and "corrupt" not in parts[1],
        "poison outbox last_error leaks no connection string or payload",
    )
    CHECKS.eq(parts[2], "pending", "poison outbox remains pending while payload is malformed")
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM projection_outbox "
            f"WHERE event_id = '{t3_resolve_event}' AND processed_at IS NOT NULL"
        ),
        "1",
        "valid T3 row processed despite poison row",
    )

    # Repairing the payload lets the retry succeed without dropping the row.
    psql(
        "UPDATE projection_outbox SET payload = '"
        + poison_original_payload.replace("'", "''")
        + f"'::jsonb WHERE event_id = '{poison_event}'"
    )
    poison_timeline = wait_timeline(
        tenant_r,
        factory_r,
        poison_ticket,
        [(poison_event, "ticket.created", 1, "op-r", "operator_reporter", None, ts(330))],
        timeout=25.0,
        interval=0.4,
    )
    CHECKS.eq(
        [event["event_id"] for event in poison_timeline["events"]],
        [poison_event],
        "poison ticket timeline recovers after payload repair",
    )
    repair_deadline = time.time() + 15.0
    repaired_state = ""
    while time.time() < repair_deadline:
        repaired_state = psql(
            "SELECT CASE WHEN processed_at IS NULL THEN 'pending' ELSE 'done' END || '|' || "
            "coalesce(last_error, 'null') || '|' || attempts FROM projection_outbox "
            f"WHERE event_id = '{poison_event}'"
        )
        if repaired_state.startswith("done|"):
            break
        time.sleep(0.3)
    CHECKS.eq(
        "|".join(repaired_state.split("|")[:2]),
        "done|null",
        "repaired poison row marked processed and last_error cleared",
    )
    CHECKS.ok(
        repaired_state.split("|")[2].isdigit() and int(repaired_state.split("|")[2]) >= 1,
        "repaired poison row retains attempt count",
    )

    # ------------------------------------------------------------------ 11
    section("11. Concurrency and duplicate event_id handling")
    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant C {rid}"))
    CHECKS.eq(resp.status, 201, "create tenant C status")
    tenant_c = resp.json["id"]
    resp = http("POST", f"/v1/tenants/{tenant_c}/factories", factory_payload(f"Factory C {rid}"))
    CHECKS.eq(resp.status, 201, "create factory C status")
    factory_c = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_c}/factories/{factory_c}/assets",
        asset_payload(f"Asset C {rid}", f"QR-C-{rid}"),
    )
    CHECKS.eq(resp.status, 201, "create asset C status")
    asset_c = resp.json["id"]

    def concurrent_posts(request_fns):
        barrier = threading.Barrier(len(request_fns))

        def worker(fn):
            barrier.wait(timeout=15.0)
            return fn()

        with ThreadPoolExecutor(max_workers=len(request_fns)) as pool:
            futures = [pool.submit(worker, fn) for fn in request_fns]
            return [future.result(timeout=30.0) for future in futures]

    conc_n = 6
    conc_create_event = f"{prefix}-conc-create"
    conc_create_payload = ticket_payload(
        conc_create_event,
        asset_c,
        "operator_reporter",
        ts(400),
        "op-c",
        source_submission_id=f"odk-conc-{rid}",
        source_form_version="form-v1",
    )
    conc_create_url = f"/v1/tenants/{tenant_c}/factories/{factory_c}/tickets"
    responses = concurrent_posts(
        [lambda: http("POST", conc_create_url, conc_create_payload) for _ in range(conc_n)]
    )
    statuses = sorted(r.status for r in responses)
    CHECKS.eq(
        statuses,
        [200] * (conc_n - 1) + [201],
        "concurrent creation: one 201 and rest 200",
    )
    created = [r for r in responses if r.status == 201]
    CHECKS.eq(len(created), 1, "concurrent creation: exactly one creator")
    creator_body = assert_applied(
        created[0], 201, conc_create_event, False, "concurrent creation winner"
    )
    conc_ticket = creator_body["ticket"]["id"]
    uuid.UUID(conc_ticket)
    for idx, resp in enumerate(responses):
        if resp.status == 201:
            continue
        replay = assert_applied(
            resp, 200, conc_create_event, True, f"concurrent creation replay {idx}"
        )
        CHECKS.eq(
            replay["ticket"],
            creator_body["ticket"],
            f"concurrent creation replay {idx} snapshot",
        )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE id = '{conc_ticket}'"),
        "1",
        "concurrent creation: one ticket row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM ticket_cycles WHERE ticket_id = '{conc_ticket}'"),
        "1",
        "concurrent creation: one cycle row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{conc_create_event}'"),
        "1",
        "concurrent creation: one ledger row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id = '{conc_create_event}'"),
        "1",
        "concurrent creation: one outbox row",
    )
    CHECKS.eq(
        psql(
            f"SELECT status || '|' || cycle_no || '|' || version "
            f"FROM tickets WHERE id = '{conc_ticket}'"
        ),
        "New|1|1",
        "concurrent creation: ticket state",
    )

    conc_ack_event = f"{prefix}-conc-ack"
    resp = post_transition(
        tenant_c,
        factory_c,
        conc_ticket,
        trans_payload(
            conc_ack_event,
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            ts(410),
            "sup-c",
        ),
    )
    ack_body = assert_applied(resp, 200, conc_ack_event, False, "concurrent setup ack")
    CHECKS.eq(ack_body["ticket"]["status"], "Acknowledged", "concurrent setup ack status")

    conc_dup_event = f"{prefix}-conc-dup-resolve"
    conc_dup_payload = trans_payload(
        conc_dup_event,
        "ticket.resolved",
        "supervisor_technician",
        "Acknowledged",
        1,
        ts(420),
        "sup-c",
    )
    responses = concurrent_posts(
        [
            lambda: post_transition(tenant_c, factory_c, conc_ticket, conc_dup_payload)
            for _ in range(conc_n)
        ]
    )
    CHECKS.eq(
        [r.status for r in responses],
        [200] * conc_n,
        "concurrent duplicate transition: all 200",
    )
    non_replayed = [
        r for r in responses if isinstance(r.json, dict) and r.json.get("replayed") is False
    ]
    replayed = [
        r for r in responses if isinstance(r.json, dict) and r.json.get("replayed") is True
    ]
    CHECKS.eq(len(non_replayed), 1, "concurrent duplicate transition: exactly one first apply")
    CHECKS.eq(len(replayed), conc_n - 1, "concurrent duplicate transition: rest replayed")
    CHECKS.ok(
        non_replayed[0].header("idempotent-replay") is None,
        "concurrent duplicate transition: first apply no replay header",
    )
    first_body = assert_applied(
        non_replayed[0], 200, conc_dup_event, False, "concurrent duplicate transition winner"
    )
    for idx, resp in enumerate(replayed):
        replay_body = assert_applied(
            resp, 200, conc_dup_event, True, f"concurrent duplicate transition replay {idx}"
        )
        CHECKS.eq(
            replay_body["ticket"],
            first_body["ticket"],
            f"concurrent duplicate transition replay {idx} snapshot",
        )
    CHECKS.eq(first_body["ticket"]["status"], "Resolved", "concurrent duplicate transition: status")
    CHECKS.eq(first_body["ticket"]["version"], 3, "concurrent duplicate transition: version 3")
    CHECKS.eq(first_body["ticket"]["cycle_no"], 1, "concurrent duplicate transition: cycle 1")
    CHECKS.eq(
        psql(
            f"SELECT status || '|' || cycle_no || '|' || version "
            f"FROM tickets WHERE id = '{conc_ticket}'"
        ),
        "Resolved|1|3",
        "concurrent duplicate transition: ticket row mutated once",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{conc_dup_event}'"),
        "1",
        "concurrent duplicate transition: one ledger row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id = '{conc_dup_event}'"),
        "1",
        "concurrent duplicate transition: one outbox row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM ticket_cycles WHERE ticket_id = '{conc_ticket}'"),
        "1",
        "concurrent duplicate transition: no phantom cycle",
    )

    conc_other_create = f"{prefix}-conc-other-create"
    resp = http(
        "POST",
        conc_create_url,
        ticket_payload(conc_other_create, asset_c, "operator_reporter", ts(500), "op-c"),
    )
    body = assert_applied(
        resp, 201, conc_other_create, False, "distinct-event ticket creation"
    )
    distinct_ticket = body["ticket"]["id"]
    conc_other_ack = f"{prefix}-conc-other-ack"
    resp = post_transition(
        tenant_c,
        factory_c,
        distinct_ticket,
        trans_payload(
            conc_other_ack,
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            ts(510),
            "sup-c",
        ),
    )
    body = assert_applied(resp, 200, conc_other_ack, False, "distinct-event setup ack")
    CHECKS.eq(body["ticket"]["status"], "Acknowledged", "distinct-event setup ack status")

    distinct_event_a = f"{prefix}-conc-distinct-a"
    distinct_event_b = f"{prefix}-conc-distinct-b"
    distinct_payloads = [
        trans_payload(
            distinct_event_a,
            "ticket.resolved",
            "supervisor_technician",
            "Acknowledged",
            1,
            ts(520),
            "sup-c",
        ),
        trans_payload(
            distinct_event_b,
            "ticket.resolved",
            "supervisor_technician",
            "Acknowledged",
            1,
            ts(521),
            "sup-c",
        ),
    ]
    responses = concurrent_posts(
        [
            (lambda p=payload: post_transition(tenant_c, factory_c, distinct_ticket, p))
            for payload in distinct_payloads
        ]
    )
    by_event = {
        payload["event_id"]: resp
        for payload, resp in zip(distinct_payloads, responses)
    }
    applied = [(eid, resp) for eid, resp in by_event.items() if resp.status == 200]
    rejected = [(eid, resp) for eid, resp in by_event.items() if resp.status != 200]
    CHECKS.eq(len(applied), 1, "concurrent distinct transitions: exactly one applied")
    CHECKS.eq(len(rejected), 1, "concurrent distinct transitions: exactly one rejected")
    winner_event, winner_resp = applied[0]
    loser_event, loser_resp = rejected[0]
    CHECKS.ok(
        isinstance(winner_resp.json, dict) and winner_resp.json.get("replayed") is False,
        "concurrent distinct transitions: winner not replayed",
    )
    CHECKS.ok(
        winner_resp.header("idempotent-replay") is None,
        "concurrent distinct transitions: winner no replay header",
    )
    winner_body = assert_applied(
        winner_resp, 200, winner_event, False, "concurrent distinct transitions winner"
    )
    CHECKS.eq(winner_body["ticket"]["status"], "Resolved", "concurrent distinct transitions: status")
    CHECKS.eq(winner_body["ticket"]["version"], 3, "concurrent distinct transitions: version 3")
    CHECKS.eq(winner_body["ticket"]["cycle_no"], 1, "concurrent distinct transitions: cycle 1")
    loser_body = assert_error(
        loser_resp,
        409,
        "stale_ticket_state",
        "concurrent distinct transitions loser",
    )
    CHECKS.ok(
        loser_resp.header("idempotent-replay") is None,
        "concurrent distinct transitions: loser first record no replay header",
    )
    details = loser_body["error"]["details"]
    CHECKS.eq(details.get("event_id"), loser_event, "concurrent distinct transitions: loser event_id")
    CHECKS.eq(
        details.get("current_status"),
        "Resolved",
        "concurrent distinct transitions: loser current_status",
    )
    CHECKS.eq(
        details.get("expected_status"),
        "Acknowledged",
        "concurrent distinct transitions: loser expected_status",
    )
    CHECKS.eq(
        details.get("current_cycle_no"),
        1,
        "concurrent distinct transitions: loser current_cycle_no",
    )
    CHECKS.eq(
        psql(
            f"SELECT status || '|' || cycle_no || '|' || version "
            f"FROM tickets WHERE id = '{distinct_ticket}'"
        ),
        "Resolved|1|3",
        "concurrent distinct transitions: ticket incremented once",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM ticket_cycles WHERE ticket_id = '{distinct_ticket}'"),
        "1",
        "concurrent distinct transitions: no phantom cycle",
    )
    CHECKS.eq(
        psql(
            "SELECT outcome || '|' || coalesce(error_code, 'null') FROM event_ledger "
            f"WHERE event_id = '{winner_event}'"
        ),
        "applied|null",
        "concurrent distinct transitions: winner ledger row",
    )
    CHECKS.eq(
        psql(
            "SELECT outcome || '|' || coalesce(error_code, 'null') FROM event_ledger "
            f"WHERE event_id = '{loser_event}'"
        ),
        "rejected|stale_ticket_state",
        "concurrent distinct transitions: loser ledger row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id = '{winner_event}'"),
        "1",
        "concurrent distinct transitions: winner outbox row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM projection_outbox WHERE event_id = '{loser_event}'"),
        "0",
        "concurrent distinct transitions: loser not outboxed",
    )

    # ------------------------------------------------------------------ 12
    section("12. Append-only event ledger trigger and cycle FK")
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM pg_constraint WHERE conname = 'event_ledger_cycle_fk' "
            "AND contype = 'f' AND conrelid = 'event_ledger'::regclass"
        ),
        "1",
        "event_ledger composite cycle FK exists",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM pg_trigger "
            "WHERE tgname = 'event_ledger_no_update_delete' AND NOT tgisinternal"
        ),
        "1",
        "event_ledger update/delete trigger exists",
    )
    update_proc = psql_expect_error(
        f"UPDATE event_ledger SET actor_id = 'tampered' WHERE event_id = '{t1_create_event}'"
    )
    CHECKS.ok(update_proc.returncode != 0, "UPDATE event_ledger fails")
    CHECKS.ok(
        "append-only" in (update_proc.stderr or "").lower(),
        "UPDATE event_ledger error mentions append-only",
    )
    delete_proc = psql_expect_error(
        f"DELETE FROM event_ledger WHERE event_id = '{t1_create_event}'"
    )
    CHECKS.ok(delete_proc.returncode != 0, "DELETE event_ledger fails")
    CHECKS.ok(
        "append-only" in (delete_proc.stderr or "").lower(),
        "DELETE event_ledger error mentions append-only",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE event_id = '{t1_create_event}' AND actor_id = 'op-1'"
        ),
        "1",
        "event_ledger row intact after failed UPDATE/DELETE",
    )
    orphan_event = f"{prefix}-orphan-cycle"
    orphan_proc = psql_expect_error(
        "INSERT INTO event_ledger (event_id, tenant_id, factory_id, ticket_id, cycle_no, "
        "event_type, actor_id, actor_role, occurred_at, received_at, schema_version, "
        "payload_digest, outcome, error_code, result) VALUES "
        f"('{orphan_event}', '{tenant_a}', '{factory_a}', '{t1}', 99, 'ticket.created', "
        "'op-1', 'operator_reporter', now(), now(), 1, "
        "'0000000000000000000000000000000000000000000000000000000000000000', "
        "'applied', NULL, '{}'::jsonb)"
    )
    CHECKS.ok(orphan_proc.returncode != 0, "event_ledger insert with missing cycle fails")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{orphan_event}'"),
        "0",
        "orphan ledger insert left no row",
    )


    # ------------------------------------------------------------------ 13
    section("13. T3 authentication, memberships, and lifecycle identity")
    import hashlib

    # Public health stays unauthenticated; everything under /v1 requires a token.
    resp = http("GET", "/healthz", token=NO_AUTH)
    CHECKS.eq(resp.status, 200, "healthz works without auth")
    resp = _send("POST", "/v1/tenants", payload={"name": f"NoAuth {rid}"})
    assert_error(resp, 401, "unauthenticated", "tenant create without token")
    resp = _send(
        "POST",
        "/v1/tenants",
        payload={"name": f"BadToken {rid}"},
        headers={"Authorization": "Bearer not-a-real-token"},
    )
    assert_error(resp, 401, "unauthenticated", "tenant create with bogus token")
    resp = _send(
        "POST",
        "/v1/auth/bootstrap",
        payload={"actor_id": "x"},
        headers={"Authorization": "Bearer wrong-bootstrap-secret"},
    )
    assert_error(resp, 401, "unauthenticated", "bootstrap rejects wrong secret")

    admin_token = bootstrap_admin()
    admin_headers = {"Authorization": f"Bearer {admin_token}"}

    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant Auth {rid}"), token=admin_token)
    CHECKS.eq(resp.status, 201, "admin creates auth tenant")
    tenant_t3 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories",
        factory_payload(f"Factory Auth A {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "admin creates auth factory A")
    factory_t3_a = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories",
        factory_payload(f"Factory Auth B {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "admin creates auth factory B")
    factory_t3_b = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_a}/assets",
        asset_payload(f"Asset Auth {rid}", f"QR-AUTH-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "admin creates auth asset")
    asset_t3 = resp.json["id"]

    op_actor = f"t3-op-{rid}"
    sup_actor = f"t3-sup-{rid}"
    owner_actor = f"t3-owner-{rid}"

    def create_actor(actor_id, is_admin=False):
        return _send(
            "POST",
            "/v1/actors",
            payload={"actor_id": actor_id, "is_admin": is_admin},
            headers=admin_headers,
        )

    resp = create_actor(op_actor)
    CHECKS.eq(resp.status, 201, "create operator actor")
    op_token = resp.json["token"]
    CHECKS.ok(op_token.startswith("fb_") and len(op_token) > 60, "opaque token format")
    CHECKS.eq(resp.json["actor"].get("is_admin"), False, "operator is not admin")
    assert_error(create_actor(op_actor), 409, "actor_exists", "duplicate actor id")

    sup_token = create_actor(sup_actor).json["token"]
    owner_token = create_actor(owner_actor).json["token"]

    # Non-admin cannot create tenants or actors.
    op_headers = {"Authorization": f"Bearer {op_token}"}
    sup_headers = {"Authorization": f"Bearer {sup_token}"}
    owner_headers = {"Authorization": f"Bearer {owner_token}"}
    resp = http("POST", "/v1/tenants", tenant_payload(f"Denied {rid}"), token=op_token)
    assert_error(resp, 403, "forbidden", "non-admin tenant creation denied")
    resp = _send(
        "POST",
        "/v1/actors",
        payload={"actor_id": f"t3-denied-{rid}"},
        headers=op_headers,
    )
    assert_error(resp, 403, "forbidden", "non-admin actor creation denied")

    # Lifecycle endpoints reject actors without a membership in the factory.
    t3_ticket_payload = {
        "event_id": f"{prefix}-auth-create",
        "asset_id": asset_t3,
        "occurred_at": ts(700),
    }
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_a}/tickets",
        t3_ticket_payload,
        token=op_token,
    )
    assert_error(resp, 403, "forbidden", "no membership cannot create ticket")

    for role, actor in (
        ("operator_reporter", op_actor),
        ("supervisor_technician", sup_actor),
        ("owner_manager", owner_actor),
    ):
        resp = http(
            "POST",
            f"/v1/tenants/{tenant_t3}/factories/{factory_t3_a}/memberships",
            {"actor_id": actor, "role": role},
            token=admin_token,
        )
        CHECKS.eq(resp.status, 200, f"assign {role}")
        CHECKS.eq(resp.json.get("created"), True, f"membership created {role}")

    resp = http(
        "GET",
        f"/v1/actors/{op_actor}/memberships",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "list actor memberships")
    CHECKS.eq(len(resp.json.get("memberships", [])), 1, "one op membership")

    # Actor identity comes from the token even when the body omits actor fields.
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_a}/tickets",
        t3_ticket_payload,
        token=op_token,
    )
    body = assert_applied(resp, 201, t3_ticket_payload["event_id"], False, "auth ticket create")
    t3_ticket = body["ticket"]["id"]
    CHECKS.eq(
        psql(
            "SELECT actor_id || '|' || actor_role FROM event_ledger "
            f"WHERE event_id = '{t3_ticket_payload['event_id']}'"
        ),
        f"{op_actor}|operator_reporter",
        "ledger actor derived from operator token",
    )

    # Same event_id with the same principal replays; a different principal conflicts.
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_a}/tickets",
        t3_ticket_payload,
        token=op_token,
    )
    assert_applied(resp, 200, t3_ticket_payload["event_id"], True, "auth create replay")
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_a}/tickets",
        t3_ticket_payload,
        token=sup_token,
    )
    assert_error(resp, 409, "event_id_conflict", "same event_id different token conflicts")

    # Spoofed actor identity or unheld role is rejected.
    spoofed = {
        "event_id": f"{prefix}-auth-spoof",
        "event_type": "ticket.acknowledged",
        "actor_id": sup_actor,
        "actor_role": "supervisor_technician",
        "occurred_at": ts(710),
        "expected_status": "New",
        "expected_cycle_no": 1,
    }
    resp = http(
        "POST",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket) + "/transitions",
        spoofed,
        token=op_token,
    )
    assert_error(resp, 403, "forbidden", "token actor cannot claim another actor_id")
    wrong_role = dict(spoofed)
    wrong_role["actor_id"] = op_actor
    resp = http(
        "POST",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket) + "/transitions",
        wrong_role,
        token=op_token,
    )
    assert_error(resp, 403, "forbidden", "token actor cannot claim unheld role")

    # Normal lifecycle with token-derived roles: ack (supervisor), resolve (supervisor), verify (owner).
    ack_event = f"{prefix}-auth-ack"
    resp = http(
        "POST",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket) + "/transitions",
        {
            "event_id": ack_event,
            "event_type": "ticket.acknowledged",
            "occurred_at": ts(720),
            "expected_status": "New",
            "expected_cycle_no": 1,
        },
        token=sup_token,
    )
    assert_applied(resp, 200, ack_event, False, "auth supervisor ack")
    CHECKS.eq(
        psql(
            "SELECT actor_id || '|' || actor_role FROM event_ledger "
            f"WHERE event_id = '{ack_event}'"
        ),
        f"{sup_actor}|supervisor_technician",
        "ledger actor derived from supervisor token",
    )
    resolve_event = f"{prefix}-auth-resolve"
    resp = http(
        "POST",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket) + "/transitions",
        {
            "event_id": resolve_event,
            "event_type": "ticket.resolved",
            "occurred_at": ts(730),
            "expected_status": "Acknowledged",
            "expected_cycle_no": 1,
        },
        token=sup_token,
    )
    assert_applied(resp, 200, resolve_event, False, "auth supervisor resolve")
    verify_event = f"{prefix}-auth-verify"
    resp = http(
        "POST",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket) + "/transitions",
        {
            "event_id": verify_event,
            "event_type": "ticket.verified",
            "occurred_at": ts(740),
            "expected_status": "Resolved",
            "expected_cycle_no": 1,
        },
        token=owner_token,
    )
    assert_applied(resp, 200, verify_event, False, "auth owner verify")
    CHECKS.eq(
        psql(
            "SELECT actor_id || '|' || actor_role FROM event_ledger "
            f"WHERE event_id = '{verify_event}'"
        ),
        f"{owner_actor}|owner_manager",
        "ledger actor derived from owner token",
    )

    # Reads require membership unless the actor is a platform admin.
    resp = http("GET", ticket_path(tenant_t3, factory_t3_a, t3_ticket), token=op_token)
    CHECKS.eq(resp.status, 200, "member reads ticket")
    resp = http("GET", ticket_path(tenant_t3, factory_t3_a, t3_ticket), token=admin_token)
    CHECKS.eq(resp.status, 200, "admin reads any ticket")
    resp = http(
        "GET",
        ticket_path(tenant_t3, factory_t3_b, t3_ticket),
        token=op_token,
    )
    assert_error(resp, 403, "forbidden", "cross-factory read denied")
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_b}/tickets",
        {
            "event_id": f"{prefix}-auth-cross-create",
            "asset_id": asset_t3,
            "occurred_at": ts(750),
        },
        token=op_token,
    )
    assert_error(resp, 403, "forbidden", "cross-factory ticket create denied")
    resp = http(
        "POST",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket) + "/transitions",
        {
            "event_id": f"{prefix}-auth-noauth",
            "event_type": "ticket.still_down",
            "occurred_at": ts(760),
            "expected_status": "Verified",
            "expected_cycle_no": 1,
        },
        token=NO_AUTH,
    )
    assert_error(resp, 401, "unauthenticated", "transition without token")

    # Membership removal revokes scope access; membership assignment restores it.
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_b}/memberships",
        {"actor_id": op_actor, "role": "operator_reporter"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "assign op in factory B")
    resp = http("GET", ticket_path(tenant_t3, factory_t3_b, t3_ticket), token=op_token)
    assert_error(resp, 404, "not_found", "member passes authz then sees scope 404")
    quoted_op = urllib.parse.quote(op_actor, safe="")
    resp = http(
        "DELETE",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_b}/memberships/{quoted_op}/operator_reporter",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "remove op membership in factory B")
    resp = http("GET", ticket_path(tenant_t3, factory_t3_b, t3_ticket), token=op_token)
    assert_error(resp, 403, "forbidden", "removed membership denies access")

    # Token rotation and revocation.
    rot_actor = f"t3-rot-{rid}"
    salt = create_actor(rot_actor)
    CHECKS.eq(salt.status, 201, "create rotate actor")
    rot_token1 = salt.json["token"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_a}/memberships",
        {"actor_id": rot_actor, "role": "operator_reporter"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "assign rotate actor")
    resp = http(
        "GET",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket),
        token=rot_token1,
    )
    CHECKS.eq(resp.status, 200, "rotated actor initial token works")
    quoted_rot = urllib.parse.quote(rot_actor, safe="")
    resp = http(
        "POST",
        f"/v1/actors/{quoted_rot}/tokens/rotate",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "rotate token")
    rot_token2 = resp.json["token"]
    CHECKS.ok(rot_token2 != rot_token1, "rotated token differs")
    resp = http(
        "GET",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket),
        token=rot_token1,
    )
    assert_error(resp, 401, "unauthenticated", "old token rejected after rotate")
    resp = http(
        "GET",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket),
        token=rot_token2,
    )
    CHECKS.eq(resp.status, 200, "new token works after rotate")
    resp = http(
        "POST",
        f"/v1/actors/{quoted_rot}/tokens/revoke",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "revoke tokens")
    CHECKS.ok(resp.json.get("revoked_tokens", 0) >= 1, "revoked at least one token")
    resp = http(
        "GET",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket),
        token=rot_token2,
    )
    assert_error(resp, 401, "unauthenticated", "token rejected after revoke")

    # Tokens are stored only as SHA-256 hashes.
    row_hash = psql(
        "SELECT token_hash FROM actor_tokens "
        f"WHERE actor_id = '{op_actor}' AND revoked_at IS NULL LIMIT 1"
    )
    CHECKS.eq(
        row_hash,
        hashlib.sha256(op_token.encode("utf-8")).hexdigest(),
        "stored token hash is SHA-256 of bearer token",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM actor_tokens WHERE token_hash = '{op_token}'"),
        "0",
        "plaintext token is not stored",
    )

    # Multi-role actor must select a held role explicitly.
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t3}/factories/{factory_t3_a}/memberships",
        {"actor_id": op_actor, "role": "owner_manager"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "assign second role to op")
    multi_event = f"{prefix}-auth-multi"
    base_resolve = {
        "event_id": multi_event,
        "event_type": "ticket.reopened",
        "occurred_at": ts(770),
        "expected_status": "Verified",
        "expected_cycle_no": 1,
        "reason": "recurrence",
    }
    resp = http(
        "POST",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket) + "/transitions",
        base_resolve,
        token=op_token,
    )
    assert_error(resp, 400, "invalid_request", "multi-role needs explicit actor_role")
    with_role = dict(base_resolve, actor_role="owner_manager")
    resp = http(
        "POST",
        ticket_path(tenant_t3, factory_t3_a, t3_ticket) + "/transitions",
        with_role,
        token=op_token,
    )
    assert_applied(resp, 200, multi_event, False, "multi-role explicit selection applied")
    CHECKS.eq(
        psql(
            "SELECT actor_role FROM event_ledger "
            f"WHERE event_id = '{multi_event}'"
        ),
        "owner_manager",
        "explicit selected role recorded",
    )


    # ------------------------------------------------------------------ 14
    section("14. Ticketing read API, event-time integrity, and source uniqueness")

    admin_token = bootstrap_admin()
    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant T14 {rid}"), token=admin_token)
    CHECKS.eq(resp.status, 201, "T14 tenant created")
    tenant_t14 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t14}/factories",
        factory_payload(f"Factory T14 A {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T14 factory A created")
    factory_t14_a = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t14}/factories",
        factory_payload(f"Factory T14 B {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T14 factory B created")
    factory_t14_b = resp.json["id"]

    def t14_asset(factory_id, label, qr):
        r = http(
            "POST",
            f"/v1/tenants/{tenant_t14}/factories/{factory_id}/assets",
            asset_payload(label, qr),
            token=admin_token,
        )
        if r.status != 201:
            raise RuntimeError(f"T14 asset create failed: {r.status} {r.text()}")
        return r.json["id"]

    asset_t14_a1 = t14_asset(factory_t14_a, f"Asset T14 A1 {rid}", f"QR-T14-A1-{rid}")
    asset_t14_a2 = t14_asset(factory_t14_a, f"Asset T14 A2 {rid}", f"QR-T14-A2-{rid}")
    asset_t14_b1 = t14_asset(factory_t14_b, f"Asset T14 B1 {rid}", f"QR-T14-B1-{rid}")

    op_t14 = f"t14-op-{rid}"
    sup_t14 = f"t14-sup-{rid}"
    outsider_t14 = f"t14-outsider-{rid}"
    op_t14_token = ensure_actor_token(op_t14)
    sup_t14_token = ensure_actor_token(sup_t14)
    outsider_t14_token = ensure_actor_token(outsider_t14)
    ensure_membership(tenant_t14, factory_t14_a, op_t14, "operator_reporter")
    ensure_membership(tenant_t14, factory_t14_a, sup_t14, "supervisor_technician")
    ensure_membership(tenant_t14, factory_t14_b, op_t14, "operator_reporter")

    list_path_a = f"/v1/tenants/{tenant_t14}/factories/{factory_t14_a}/tickets"
    list_path_b = f"/v1/tenants/{tenant_t14}/factories/{factory_t14_b}/tickets"

    # Empty list shape.
    resp = http("GET", list_path_a, token=op_t14_token)
    CHECKS.eq(resp.status, 200, "T14 empty ticket list")
    CHECKS.eq(resp.json, {"tickets": [], "next_cursor": None}, "T14 empty list shape")

    # Create three tickets in factory A; t2 and t3 share created_at to test id tie-breaking.
    sub1 = f"t14-sub-{rid}-1"
    t14_create_1 = {
        "event_id": f"{prefix}-t14-create-1",
        "asset_id": asset_t14_a1,
        "occurred_at": ts(4010),
        "source_submission_id": sub1,
        "source_form_version": "form-v1",
    }
    resp = http("POST", list_path_a, t14_create_1, token=op_t14_token)
    CHECKS.eq(resp.status, 201, "T14 create ticket 1")
    ticket_t14_1 = resp.json["ticket"]
    t14_create_2 = {
        "event_id": f"{prefix}-t14-create-2",
        "asset_id": asset_t14_a1,
        "occurred_at": ts(4030),
    }
    resp = http("POST", list_path_a, t14_create_2, token=op_t14_token)
    CHECKS.eq(resp.status, 201, "T14 create ticket 2")
    ticket_t14_2 = resp.json["ticket"]
    t14_create_3 = {
        "event_id": f"{prefix}-t14-create-3",
        "asset_id": asset_t14_a2,
        "occurred_at": ts(4030),
    }
    resp = http("POST", list_path_a, t14_create_3, token=op_t14_token)
    CHECKS.eq(resp.status, 201, "T14 create ticket 3")
    ticket_t14_3 = resp.json["ticket"]

    expected_order = [
        row[1]
        for row in sorted(
            [
                (ticket_t14_1["created_at"], ticket_t14_1["id"]),
                (ticket_t14_2["created_at"], ticket_t14_2["id"]),
                (ticket_t14_3["created_at"], ticket_t14_3["id"]),
            ],
            reverse=True,
        )
    ]

    # Default list ordering and summary shape.
    resp = http("GET", list_path_a, token=op_t14_token)
    CHECKS.eq(resp.status, 200, "T14 list tickets as member")
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        expected_order,
        "T14 list ordered by created_at DESC, id DESC",
    )
    CHECKS.eq(resp.json.get("next_cursor"), None, "T14 single-page next_cursor null")
    summary_fields = {
        "id",
        "tenant_id",
        "factory_id",
        "asset_id",
        "status",
        "cycle_no",
        "version",
        "created_at",
        "updated_at",
    }
    CHECKS.eq(
        set(resp.json["tickets"][0].keys()),
        summary_fields,
        "T14 list summary fields",
    )
    CHECKS.ok(
        all("cycles" not in t for t in resp.json["tickets"]),
        "T14 list summary omits cycle history",
    )

    # Keyset pagination with limit=2.
    resp = http("GET", f"{list_path_a}?limit=2", token=op_t14_token)
    CHECKS.eq(resp.status, 200, "T14 list page 1")
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        expected_order[:2],
        "T14 list page 1 contents",
    )
    page1_cursor = resp.json.get("next_cursor")
    CHECKS.ok(isinstance(page1_cursor, str) and bool(page1_cursor), "T14 page 1 cursor present")
    query2 = urllib.parse.urlencode({"limit": "2", "cursor": page1_cursor})
    resp = http("GET", f"{list_path_a}?{query2}", token=op_t14_token)
    CHECKS.eq(resp.status, 200, "T14 list page 2")
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        expected_order[2:],
        "T14 list page 2 contents",
    )
    CHECKS.eq(resp.json.get("next_cursor"), None, "T14 last page cursor null")

    # Limit=1 walks each page; page 3 has exactly one row and no cursor.
    resp = http("GET", f"{list_path_a}?limit=1", token=op_t14_token)
    CHECKS.eq(resp.status, 200, "T14 limit=1 page 1")
    CHECKS.eq(resp.json["tickets"][0]["id"], expected_order[0], "T14 limit=1 page 1 row")
    cursor_first = resp.json["next_cursor"]
    query_next = urllib.parse.urlencode({"limit": "1", "cursor": cursor_first})
    resp = http("GET", f"{list_path_a}?{query_next}", token=op_t14_token)
    CHECKS.eq(resp.status, 200, "T14 limit=1 page 2")
    CHECKS.eq(resp.json["tickets"][0]["id"], expected_order[1], "T14 limit=1 page 2 row")

    # Filters.
    resp = http("GET", f"{list_path_a}?status=New", token=op_t14_token)
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        expected_order,
        "T14 status=New filter",
    )
    resp = http("GET", f"{list_path_a}?status=Verified", token=op_t14_token)
    CHECKS.eq(resp.status, 200, "T14 status=Verified empty filter")
    CHECKS.eq(resp.json, {"tickets": [], "next_cursor": None}, "T14 empty filtered list")
    resp = http("GET", f"{list_path_a}?asset_id={asset_t14_a2}", token=op_t14_token)
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        [ticket_t14_3["id"]],
        "T14 asset filter",
    )
    query_filter = urllib.parse.urlencode(
        {"status": "New", "asset_id": asset_t14_a1, "limit": "100"}
    )
    resp = http("GET", f"{list_path_a}?{query_filter}", token=op_t14_token)
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        [
            tid
            for tid in expected_order
            if tid in (ticket_t14_1["id"], ticket_t14_2["id"])
        ],
        "T14 combined status and asset filter",
    )

    # Invalid query inputs.
    for bad_query, label in (
        ("status=Closed", "Closed is not a status"),
        ("status=Newest", "unknown status value"),
        ("limit=0", "limit below range"),
        ("limit=101", "limit above range"),
        ("limit=-1", "negative limit"),
        ("limit=abc", "non-integer limit"),
        ("asset_id=not-a-uuid", "asset_id not a UUID"),
        ("cursor=bogus", "bad cursor"),
        ("cursor=v1.abc.00000000-0000-0000-0000-000000000000", "cursor bad micros"),
        ("cursor=v1.0.not-a-uuid", "cursor bad uuid"),
        ("cursor=v1.0.00000000-0000-0000-0000-000000000000.extra", "cursor extra part"),
        ("unknown=1", "unknown query parameter"),
    ):
        resp = http("GET", f"{list_path_a}?{bad_query}", token=op_t14_token)
        assert_error(resp, 400, "invalid_request", f"T14 list invalid {label}")

    # Authorization and scoping.
    resp = http("GET", list_path_a, token=NO_AUTH)
    assert_error(resp, 401, "unauthenticated", "T14 list requires auth")
    resp = http("GET", list_path_a, token=outsider_t14_token)
    assert_error(resp, 403, "forbidden", "T14 list requires membership")
    resp = http("GET", list_path_a, token=admin_token)
    CHECKS.eq(resp.status, 200, "T14 admin can list tickets")
    CHECKS.eq(len(resp.json.get("tickets", [])), 3, "T14 admin list returns 3 tickets")
    missing_factory = str(uuid.uuid4())
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_t14}/factories/{missing_factory}/tickets",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T14 list unknown factory")

    # Source-submission uniqueness is per factory: same source id in factory B succeeds.
    resp = http("POST", list_path_b, {
        "event_id": f"{prefix}-t14-create-b1",
        "asset_id": asset_t14_b1,
        "occurred_at": ts(4040),
        "source_submission_id": sub1,
    }, token=op_t14_token)
    CHECKS.eq(resp.status, 201, "T14 same source_submission_id allowed in another factory")
    ticket_t14_b = resp.json["ticket"]
    resp = http("GET", list_path_b, token=op_t14_token)
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        [ticket_t14_b["id"]],
        "T14 factory B list is isolated",
    )
    resp = http("GET", list_path_a, token=op_t14_token)
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        expected_order,
        "T14 factory A list unaffected by factory B ticket",
    )

    # Event-time integrity: future timestamps rejected on creation and transition.
    future_stamp = utc_stamp(datetime.now(timezone.utc) + timedelta(hours=1))
    future_create_event = f"{prefix}-t14-future-create"
    resp = http("POST", list_path_a, {
        "event_id": future_create_event,
        "asset_id": asset_t14_a1,
        "occurred_at": future_stamp,
    }, token=op_t14_token)
    assert_error(resp, 400, "invalid_request", "T14 future occurred_at rejected on create")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{future_create_event}'"),
        "0",
        "T14 future create not ledgered",
    )
    future_ack_event = f"{prefix}-t14-future-ack"
    resp = http(
        "POST",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]) + "/transitions",
        trans_payload(
            future_ack_event,
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            future_stamp,
            sup_t14,
        ),
        token=sup_t14_token,
    )
    assert_error(resp, 400, "invalid_request", "T14 future occurred_at rejected on transition")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{future_ack_event}'"),
        "0",
        "T14 future transition not ledgered",
    )

    # Transition timestamps must not precede the latest current-cycle timestamp.
    early_ack_event = f"{prefix}-t14-early-ack"
    resp = http(
        "POST",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]) + "/transitions",
        trans_payload(
            early_ack_event,
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            ts(4009),
            sup_t14,
        ),
        token=sup_t14_token,
    )
    assert_error(resp, 400, "invalid_request", "T14 transition before cycle opened rejected")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{early_ack_event}'"),
        "0",
        "T14 early transition not ledgered",
    )
    resp = http(
        "GET",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]),
        token=sup_t14_token,
    )
    CHECKS.eq(resp.json.get("status"), "New", "T14 early transition left status unchanged")
    CHECKS.eq(resp.json.get("version"), 1, "T14 early transition left version unchanged")

    # Equality with the current timestamp is allowed; ordering is then enforced.
    ack_event = f"{prefix}-t14-ack"
    resp = http(
        "POST",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]) + "/transitions",
        trans_payload(
            ack_event,
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            ts(4010),
            sup_t14,
        ),
        token=sup_t14_token,
    )
    assert_applied(resp, 200, ack_event, False, "T14 ack equal to opened_at allowed")
    CHECKS.eq(
        resp.json["ticket"]["cycles"][0]["acknowledged_at"],
        ts(4010),
        "T14 ack timestamp equals opened_at",
    )

    early_resolve_event = f"{prefix}-t14-early-resolve"
    resp = http(
        "POST",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]) + "/transitions",
        trans_payload(
            early_resolve_event,
            "ticket.resolved",
            "supervisor_technician",
            "Acknowledged",
            1,
            ts(4009),
            sup_t14,
        ),
        token=sup_t14_token,
    )
    assert_error(resp, 400, "invalid_request", "T14 resolve before acknowledged_at rejected")

    resolve_event = f"{prefix}-t14-resolve"
    resp = http(
        "POST",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]) + "/transitions",
        trans_payload(
            resolve_event,
            "ticket.resolved",
            "supervisor_technician",
            "Acknowledged",
            1,
            ts(4015),
            sup_t14,
        ),
        token=sup_t14_token,
    )
    assert_applied(resp, 200, resolve_event, False, "T14 resolve ordered after ack")

    early_verify_event = f"{prefix}-t14-early-verify"
    resp = http(
        "POST",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]) + "/transitions",
        trans_payload(
            early_verify_event,
            "ticket.verified",
            "operator_reporter",
            "Resolved",
            1,
            ts(4014),
            op_t14,
        ),
        token=op_t14_token,
    )
    assert_error(resp, 400, "invalid_request", "T14 verify before resolved_at rejected")

    verify_event = f"{prefix}-t14-verify"
    resp = http(
        "POST",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]) + "/transitions",
        trans_payload(
            verify_event,
            "ticket.verified",
            "operator_reporter",
            "Resolved",
            1,
            ts(4020),
            op_t14,
        ),
        token=op_t14_token,
    )
    assert_applied(resp, 200, verify_event, False, "T14 verify ordered after resolve")

    # Replaying an older accepted event still returns its recorded outcome.
    resp = http(
        "POST",
        ticket_path(tenant_t14, factory_t14_a, ticket_t14_1["id"]) + "/transitions",
        trans_payload(
            ack_event,
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            ts(4010),
            sup_t14,
        ),
        token=sup_t14_token,
    )
    replay_body = assert_applied(resp, 200, ack_event, True, "T14 old ack replay after verify")
    CHECKS.eq(
        replay_body["ticket"]["status"],
        "Acknowledged",
        "T14 replay returns recorded snapshot, not current state",
    )

    # Filtering reflects the transitioned status.
    resp = http("GET", f"{list_path_a}?status=Verified", token=op_t14_token)
    CHECKS.eq(
        [t["id"] for t in resp.json.get("tickets", [])],
        [ticket_t14_1["id"]],
        "T14 status=Verified filter after verify",
    )

    # Source-submission uniqueness: new event_id + reused source_submission_id conflicts.
    dup_source_event = f"{prefix}-t14-dup-source"
    resp = http("POST", list_path_a, {
        "event_id": dup_source_event,
        "asset_id": asset_t14_a1,
        "occurred_at": ts(4050),
        "source_submission_id": sub1,
    }, token=op_t14_token)
    dup_body = assert_error(
        resp, 409, "source_submission_conflict", "T14 duplicate source submission"
    )
    CHECKS.eq(
        dup_body["error"]["details"].get("source_submission_id"),
        sub1,
        "T14 source conflict reports source reference",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{dup_source_event}'"),
        "0",
        "T14 source conflict not ledgered",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM tickets "
            f"WHERE tenant_id = '{tenant_t14}' AND factory_id = '{factory_t14_a}'"
        ),
        "3",
        "T14 source conflict created no ticket",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM tickets "
            f"WHERE tenant_id = '{tenant_t14}' AND factory_id = '{factory_t14_a}' "
            "AND status = 'Verified'"
        ),
        "1",
        "T14 source conflict did not mutate existing tickets",
    )

    # Same event_id + same payload still replays; different payload still conflicts.
    resp = http("POST", list_path_a, t14_create_1, token=op_t14_token)
    replay_create = assert_applied(
        resp, 200, t14_create_1["event_id"], True, "T14 create replay with source id"
    )
    CHECKS.eq(
        replay_create["ticket"]["id"],
        ticket_t14_1["id"],
        "T14 create replay returns same ticket",
    )
    conflict_payload_14 = dict(t14_create_1, occurred_at=ts(4011))
    resp = http("POST", list_path_a, conflict_payload_14, token=op_t14_token)
    assert_error(
        resp, 409, "event_id_conflict", "T14 create replay with different payload conflicts"
    )

    # Concurrent creations with the same source_submission_id and distinct event ids:
    # exactly one succeeds, the other is a source conflict, one ticket is created.
    conc_source = f"t14-sub-{rid}-conc"
    conc_event_a = f"{prefix}-t14-conc-source-a"
    conc_event_b = f"{prefix}-t14-conc-source-b"

    def conc_create(event_id):
        return http("POST", list_path_a, {
            "event_id": event_id,
            "asset_id": asset_t14_a2,
            "occurred_at": ts(4060),
            "source_submission_id": conc_source,
        }, token=op_t14_token)

    with ThreadPoolExecutor(max_workers=2) as pool:
        conc_results = [
            f.result(timeout=30)
            for f in [pool.submit(conc_create, conc_event_a), pool.submit(conc_create, conc_event_b)]
        ]
    conc_ok = [r for r in conc_results if r.status == 201]
    conc_conflicts = [r for r in conc_results if r.status == 409]
    CHECKS.eq(len(conc_ok), 1, "T14 concurrent same-source: exactly one 201")
    CHECKS.eq(len(conc_conflicts), 1, "T14 concurrent same-source: exactly one 409")
    if conc_conflicts:
        assert_error(
            conc_conflicts[0],
            409,
            "source_submission_conflict",
            "T14 concurrent same-source conflict",
        )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE tenant_id = '{tenant_t14}' AND factory_id = '{factory_t14_a}' "
            f"AND source_submission_id = '{conc_source}'"
        ),
        "1",
        "T14 concurrent same-source: one creation ledger row",
    )

    # DB-level invariants exist and reject non-monotonic timestamps.
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM pg_indexes "
            "WHERE indexname = 'event_ledger_creation_source_uidx'"
        ),
        "1",
        "T14 source-submission unique index exists",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM pg_constraint WHERE conname IN ("
            "'tickets_updated_after_created',"
            "'ticket_cycles_ack_after_open',"
            "'ticket_cycles_resolve_after_ack',"
            "'ticket_cycles_verify_after_resolve',"
            "'ticket_cycles_ended_after_latest')"
        ),
        "5",
        "T14 timestamp ordering constraints exist",
    )
    constraint_attempt = psql_expect_error(
        "BEGIN; "
        "UPDATE ticket_cycles SET acknowledged_at = opened_at - interval '1 second' "
        f"WHERE ticket_id = '{ticket_t14_1['id']}' AND cycle_no = 1; "
        "ROLLBACK;"
    )
    CHECKS.ok(
        constraint_attempt.returncode != 0
        and "ticket_cycles_ack_after_open" in (constraint_attempt.stderr or ""),
        "T14 database check constraint rejects non-monotonic acknowledged_at",
    )

    # ------------------------------------------------------------------ 15
    section("15. Directory read APIs: tenants, factories, assets, and QR lookup")

    admin_token = bootstrap_admin()
    resp = http(
        "POST", "/v1/tenants", tenant_payload(f"Tenant T15 A {rid}"), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T15 tenant A created")
    tenant_a = resp.json
    tenant_a_id = tenant_a["id"]
    resp = http(
        "POST", "/v1/tenants", tenant_payload(f"Tenant T15 B {rid}"), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T15 tenant B created")
    tenant_b = resp.json
    tenant_b_id = tenant_b["id"]

    factory_a1_path = f"/v1/tenants/{tenant_a_id}/factories"
    resp = http(
        "POST", factory_a1_path, factory_payload(f"Factory T15 A1 {rid}"), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T15 factory A1 created")
    factory_a1 = resp.json
    fa1 = factory_a1["id"]
    resp = http(
        "POST", factory_a1_path, factory_payload(f"Factory T15 A2 {rid}"), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T15 factory A2 created")
    factory_a2 = resp.json
    fa2 = factory_a2["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_b_id}/factories",
        factory_payload(f"Factory T15 B1 {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T15 factory B1 created")
    factory_b1 = resp.json
    fb1 = factory_b1["id"]

    shared_qr = f"qr-t15-shared-{rid}"
    padded_qr_raw = f"  qr-t15-padded-{rid}  "
    padded_qr = padded_qr_raw.strip()
    a3_qr = f"qr-t15-a3-{rid}"
    b1_qr = f"qr-t15-b1-{rid}"

    assets_a1_path = f"/v1/tenants/{tenant_a_id}/factories/{fa1}/assets"
    resp = http("POST", assets_a1_path, asset_payload(f"Asset T15 A1 {rid}", shared_qr), token=admin_token)
    CHECKS.eq(resp.status, 201, "T15 asset A1 created")
    asset_a1 = resp.json
    resp = http(
        "POST",
        assets_a1_path,
        asset_payload(f"Asset T15 A2 {rid}", padded_qr_raw),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T15 asset A2 created")
    asset_a2 = resp.json
    CHECKS.eq(asset_a2.get("qr_code"), padded_qr, "T15 asset A2 QR stored trimmed")
    resp = http(
        "POST",
        assets_a1_path,
        asset_payload(f"Asset T15 A3 {rid}", a3_qr),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T15 asset A3 created")
    asset_a3 = resp.json

    assets_a2_path = f"/v1/tenants/{tenant_a_id}/factories/{fa2}/assets"
    resp = http(
        "POST", assets_a2_path, asset_payload(f"Asset T15 A4 {rid}", shared_qr), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T15 asset A4 created in factory A2 with same QR")
    asset_a4 = resp.json

    assets_b1_path = f"/v1/tenants/{tenant_b_id}/factories/{fb1}/assets"
    resp = http(
        "POST", assets_b1_path, asset_payload(f"Asset T15 B1 {rid}", b1_qr), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T15 asset B1 created")
    asset_b1 = resp.json

    tenant_a_id_by_asset = {a["id"]: a for a in (asset_a1, asset_a2, asset_a3)}
    tenant_a_id_by_asset[asset_a4["id"]] = asset_a4

    # Membership: operator is a member of factory A1 only, not A2 or B1.
    op_actor = f"e2e-t15-op-{rid}"
    op_token = ensure_actor_token(op_actor)
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_a_id}/factories/{fa1}/memberships",
        {"actor_id": op_actor, "role": "operator_reporter"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T15 op membership assigned in factory A1")

    # Tenant detail: admin-only.
    resp = http("GET", f"/v1/tenants/{tenant_a_id}", token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 admin reads tenant A detail")
    CHECKS.eq(resp.json, tenant_a, "T15 tenant A detail equals created record")
    resp = http("GET", f"/v1/tenants/{tenant_b_id}", token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 admin reads tenant B detail")
    CHECKS.eq(resp.json, tenant_b, "T15 tenant B detail equals created record")
    resp = http("GET", f"/v1/tenants/{uuid.uuid4()}", token=admin_token)
    assert_error(resp, 404, "not_found", "T15 unknown tenant detail")
    resp = http("GET", "/v1/tenants/not-a-uuid", token=admin_token)
    assert_error(resp, 400, "invalid_request", "T15 invalid tenant UUID path")
    resp = http("GET", "/v1/tenants", token=op_token)
    assert_error(resp, 403, "forbidden", "T15 non-admin tenant list denied")
    resp = http("GET", f"/v1/tenants/{tenant_a_id}", token=op_token)
    assert_error(resp, 403, "forbidden", "T15 non-admin denied")

    # Tenant list: admin-only keyset pagination.
    expected_tenants = psql(
        "SELECT id FROM tenants ORDER BY created_at DESC, id DESC LIMIT 2"
    ).splitlines()
    CHECKS.eq(len(expected_tenants), 2, "T15 at least two tenants exist")
    CHECKS.ok(
        {expected_tenants[0], expected_tenants[1]} == {tenant_a_id, tenant_b_id},
        "T15 newest tenants are this section's tenants",
    )
    resp = http("GET", "/v1/tenants?limit=1", token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 tenant list page 1 status")
    CHECKS.eq(set(resp.json.keys()), {"tenants", "next_cursor"}, "T15 tenant list shape")
    CHECKS.eq(
        set(resp.json["tenants"][0].keys()),
        {"id", "name", "created_at"},
        "T15 tenant list record shape",
    )
    CHECKS.eq(resp.json["tenants"][0]["id"], expected_tenants[0], "T15 tenant list page 1 order")
    session_t15 = resp.json["next_cursor"]
    CHECKS.ok(
        isinstance(session_t15, str) and session_t15.startswith("v1."),
        "T15 tenant list page 1 cursor",
    )
    resp = http(
        "GET",
        f"/v1/tenants?limit=1&cursor={urllib.parse.quote(session_t15)}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T15 tenant list page 2 status")
    CHECKS.eq(len(resp.json["tenants"]), 1, "T15 tenant list page 2 size")
    CHECKS.eq(resp.json["tenants"][0]["id"], expected_tenants[1], "T15 tenant list page 2 order")

    for label, query in [
        ("limit zero", "limit=0"),
        ("limit over max", "limit=101"),
        ("limit not integer", "limit=abc"),
        ("bad cursor", "cursor=not-a-cursor"),
        ("unknown param", "extra=1"),
    ]:
        resp = http("GET", f"/v1/tenants?{query}", token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T15 tenant list {label}")

    # Factory detail: admin or factory member; unknown -> 404 before membership.
    resp = http("GET", f"/v1/tenants/{tenant_a_id}/factories/{fa1}", token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 admin reads factory A1")
    CHECKS.eq(resp.json, factory_a1, "T15 factory A1 detail equals created record")
    resp = http("GET", f"/v1/tenants/{tenant_a_id}/factories/{fa1}", token=op_token)
    CHECKS.eq(resp.status, 200, "T15 member reads factory A1")
    CHECKS.eq(resp.json, factory_a1, "T15 member factory A1 detail equals created record")
    resp = http("GET", f"/v1/tenants/{tenant_a_id}/factories/{fa2}", token=op_token)
    assert_error(resp, 403, "forbidden", "T15 non-member denied other factory A2")
    resp = http(
        "GET", f"/v1/tenants/{tenant_b_id}/factories/{fb1}", token=admin_token
    )
    CHECKS.eq(resp.status, 200, "T15 admin reads factory B1")
    CHECKS.eq(resp.json, factory_b1, "T15 factory B1 detail equals created record")
    resp = http(
        "GET", f"/v1/tenants/{tenant_a_id}/factories/{uuid.uuid4()}", token=admin_token
    )
    assert_error(resp, 404, "not_found", "T15 unknown factory detail")
    resp = http(
        "GET", f"/v1/tenants/{tenant_b_id}/factories/{fa1}", token=admin_token
    )
    assert_error(resp, 404, "not_found", "T15 factory detail wrong tenant")

    # Factory list: admin-only; ordered created_at DESC, id DESC.
    expected_factories = psql(
        "SELECT id FROM factories "
        f"WHERE tenant_id = '{tenant_a_id}' "
        "ORDER BY created_at DESC, id DESC"
    ).splitlines()
    CHECKS.eq(len(expected_factories), 2, "T15 tenant A has two factories")
    resp = http("GET", f"/v1/tenants/{tenant_a_id}/factories?limit=1", token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 factory list page 1 status")
    CHECKS.eq(set(resp.json.keys()), {"factories", "next_cursor"}, "T15 factory list shape")
    CHECKS.eq(resp.json["factories"][0]["id"], expected_factories[0], "T15 factory page 1 order")
    factory_cursor = resp.json["next_cursor"]
    CHECKS.ok(isinstance(factory_cursor, str) and factory_cursor.startswith("v1."), "T15 factory cursor")
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_a_id}/factories?limit=1&cursor={urllib.parse.quote(factory_cursor)}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T15 factory list page 2 status")
    CHECKS.eq(resp.json["factories"][0]["id"], expected_factories[1], "T15 factory page 2 order")
    CHECKS.eq(resp.json["next_cursor"], None, "T15 factory last page has null cursor")
    resp = http("GET", f"/v1/tenants/{tenant_a_id}/factories?limit=2", token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 factory list limit 2 status")
    CHECKS.eq(
        [r["id"] for r in resp.json["factories"]],
        expected_factories,
        "T15 factory list order matches keyset",
    )
    CHECKS.eq(resp.json["next_cursor"], None, "T15 factory list complete page cursor null")
    resp = http("GET", f"/v1/tenants/{tenant_b_id}/factories", token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 tenant B factory list status")
    CHECKS.eq(resp.json["factories"], [factory_b1], "T15 tenant B factory list isolated")
    resp = http("GET", f"/v1/tenants/{tenant_a_id}/factories?limit=1", token=op_token)
    assert_error(resp, 403, "forbidden", "T15 non-admin factory list denied")
    resp = http(
        "GET", f"/v1/tenants/{uuid.uuid4()}/factories", token=admin_token
    )
    assert_error(resp, 404, "not_found", "T15 factory list unknown tenant")
    for label, query in [
        ("limit zero", "limit=0"),
        ("limit over max", "limit=101"),
        ("bad cursor", "cursor=bogus"),
        ("unknown param", "foo=1"),
    ]:
        resp = http(
            "GET", f"/v1/tenants/{tenant_a_id}/factories?{query}", token=admin_token
        )
        assert_error(resp, 400, "invalid_request", f"T15 factory list {label}")

    # Asset list: membership or admin; keyset pagination.
    expected_assets = psql(
        "SELECT id FROM assets "
        f"WHERE tenant_id = '{tenant_a_id}' AND factory_id = '{fa1}' "
        "ORDER BY created_at DESC, id DESC"
    ).splitlines()
    CHECKS.eq(len(expected_assets), 3, "T15 factory A1 has three assets")
    resp = http("GET", f"{assets_a1_path}?limit=2", token=op_token)
    CHECKS.eq(resp.status, 200, "T15 asset list page 1 status")
    CHECKS.eq(set(resp.json.keys()), {"assets", "next_cursor"}, "T15 asset list shape")
    CHECKS.eq(
        [r["id"] for r in resp.json["assets"]],
        expected_assets[:2],
        "T15 asset list page 1 order",
    )
    for record in resp.json["assets"]:
        CHECKS.eq(
            record,
            tenant_a_id_by_asset[record["id"]],
            "T15 asset list record equals created record",
        )
    asset_cursor = resp.json["next_cursor"]
    CHECKS.ok(isinstance(asset_cursor, str) and asset_cursor.startswith("v1."), "T15 asset cursor")
    resp = http(
        "GET",
        f"{assets_a1_path}?limit=2&cursor={urllib.parse.quote(asset_cursor)}",
        token=op_token,
    )
    CHECKS.eq(resp.status, 200, "T15 asset list page 2 status")
    CHECKS.eq(
        [r["id"] for r in resp.json["assets"]],
        expected_assets[2:],
        "T15 asset list page 2 order",
    )
    CHECKS.eq(resp.json["next_cursor"], None, "T15 asset last page cursor null")
    CHECKS.eq(
        resp.json["assets"][0],
        tenant_a_id_by_asset[resp.json["assets"][0]["id"]],
        "T15 asset page 2 record equals created record",
    )
    resp = http("GET", assets_a2_path, token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 admin lists factory A2 assets")
    CHECKS.eq(resp.json["assets"], [asset_a4], "T15 factory A2 asset list isolated")
    CHECKS.eq(resp.json["next_cursor"], None, "T15 single asset page cursor null")
    resp = http("GET", assets_a2_path, token=op_token)
    assert_error(resp, 403, "forbidden", "T15 non-member asset list denied")
    resp = http(
        "GET", f"/v1/tenants/{tenant_a_id}/factories/{uuid.uuid4()}/assets", token=admin_token
    )
    assert_error(resp, 404, "not_found", "T15 asset list unknown factory")
    resp = http(
        "GET", f"/v1/tenants/{tenant_b_id}/factories/{fa1}/assets", token=admin_token
    )
    assert_error(resp, 404, "not_found", "T15 asset list wrong tenant/factory pair")
    for label, query in [
        ("limit zero", "limit=0"),
        ("limit over max", "limit=101"),
        ("limit not integer", "limit=abc"),
        ("bad cursor", "cursor=v1.bad"),
        ("unknown param", "status=New"),
    ]:
        resp = http("GET", f"{assets_a1_path}?{query}", token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T15 asset list {label}")

    # Asset detail: membership or admin; unknown/cross-factory -> 404.
    asset_a1_path = f"{assets_a1_path}/{asset_a1['id']}"
    resp = http("GET", asset_a1_path, token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 admin reads asset A1")
    CHECKS.eq(resp.json, asset_a1, "T15 asset A1 detail equals created record")
    resp = http("GET", asset_a1_path, token=op_token)
    CHECKS.eq(resp.status, 200, "T15 member reads asset A1")
    CHECKS.eq(resp.json, asset_a1, "T15 member asset A1 equals created record")
    resp = http("GET", f"{assets_a2_path}/{asset_a1['id']}", token=admin_token)
    assert_error(resp, 404, "not_found", "T15 cross-factory asset detail")
    resp = http("GET", f"{assets_a2_path}/{asset_a4['id']}", token=op_token)
    assert_error(resp, 403, "forbidden", "T15 non-member asset detail denied")
    resp = http(
        "GET", f"/v1/tenants/{tenant_b_id}/factories/{fb1}/assets/{asset_a1['id']}", token=admin_token
    )
    assert_error(resp, 404, "not_found", "T15 asset detail wrong tenant")
    resp = http("GET", f"{assets_a1_path}/{uuid.uuid4()}", token=admin_token)
    assert_error(resp, 404, "not_found", "T15 unknown asset detail")
    resp = http("GET", f"{assets_a1_path}/not-a-uuid", token=admin_token)
    assert_error(resp, 400, "invalid_request", "T15 invalid asset UUID path")

    # QR lookup: exact trimmed match within factory; membership or admin.
    def by_qr_url(tenant_id: str, factory_id: str, qr: str) -> str:
        return (
            f"/v1/tenants/{tenant_id}/factories/{factory_id}/assets/by-qr"
            f"?qr_code={urllib.parse.quote(qr)}"
        )

    resp = http("GET", by_qr_url(tenant_a_id, fa1, shared_qr), token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 admin QR lookup in factory A1")
    CHECKS.eq(resp.json, asset_a1, "T15 QR lookup in factory A1 returns asset A1")
    resp = http("GET", by_qr_url(tenant_a_id, fa2, shared_qr), token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 admin QR lookup in factory A2")
    CHECKS.eq(resp.json, asset_a4, "T15 QR lookup in factory A2 returns asset A4")
    resp = http("GET", by_qr_url(tenant_a_id, fa1, shared_qr), token=op_token)
    CHECKS.eq(resp.status, 200, "T15 member QR lookup in factory A1")
    CHECKS.eq(resp.json, asset_a1, "T15 member QR lookup returns asset A1")
    resp = http("GET", by_qr_url(tenant_a_id, fa2, shared_qr), token=op_token)
    assert_error(resp, 403, "forbidden", "T15 non-member QR lookup denied")
    resp = http("GET", by_qr_url(tenant_a_id, fa1, padded_qr_raw), token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 QR lookup trims query")
    CHECKS.eq(resp.json, asset_a2, "T15 trimmed QR lookup returns asset A2")
    resp = http("GET", by_qr_url(tenant_a_id, fa1, shared_qr.upper()), token=admin_token)
    assert_error(resp, 404, "not_found", "T15 QR lookup is case-sensitive")
    resp = http("GET", by_qr_url(tenant_a_id, fa1, b1_qr), token=admin_token)
    assert_error(resp, 404, "not_found", "T15 QR lookup wrong factory/tenant")
    resp = http("GET", by_qr_url(tenant_b_id, fb1, b1_qr), token=admin_token)
    CHECKS.eq(resp.status, 200, "T15 QR lookup in factory B1")
    CHECKS.eq(resp.json, asset_b1, "T15 QR lookup in factory B1 returns asset B1")
    resp = http("GET", by_qr_url(tenant_a_id, fa1, f"qr-t15-missing-{rid}"), token=admin_token)
    assert_error(resp, 404, "not_found", "T15 unknown QR lookup")
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_a_id}/factories/{uuid.uuid4()}/assets/by-qr?qr_code={shared_qr}",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T15 QR lookup unknown factory")

    by_qr_base = f"{assets_a1_path}/by-qr"
    for label, query in [
        ("missing qr_code", ""),
        ("empty qr_code", "?qr_code="),
        ("whitespace qr_code", "?qr_code=%20%20"),
        ("overlong qr_code", f"?qr_code={'A' * 201}"),
        ("unknown param", f"?qr_code={urllib.parse.quote(shared_qr)}&extra=1"),
    ]:
        resp = http("GET", f"{by_qr_base}{query}", token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T15 QR lookup {label}")

    # Directory keyset indexes exist.
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM pg_indexes WHERE indexname IN ("
            "'idx_tenants_created',"
            "'idx_factories_tenant_created',"
            "'idx_assets_factory_created')"
        ),
        "3",
        "T15 directory keyset indexes exist",
    )

    # ------------------------------------------------------------------ 16
    section("16. Notification outbox foundation and asset QR replacement")

    admin_token = bootstrap_admin()
    resp = http(
        "POST", "/v1/tenants", tenant_payload(f"Tenant T16 {rid}"), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T16 tenant created")
    tenant_t16 = resp.json["id"]
    factory_t16_path = f"/v1/tenants/{tenant_t16}/factories"
    resp = http(
        "POST", factory_t16_path, factory_payload(f"Factory T16 A {rid}"), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T16 factory A created")
    factory_t16 = resp.json["id"]
    resp = http(
        "POST", factory_t16_path, factory_payload(f"Factory T16 B {rid}"), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T16 factory B created")
    factory_t16_b = resp.json["id"]

    assets_t16_path = f"/v1/tenants/{tenant_t16}/factories/{factory_t16}/assets"
    qr_a = f"qr-t16-a-{rid}"
    qr_b = f"qr-t16-b-{rid}"
    resp = http(
        "POST", assets_t16_path, asset_payload(f"Asset T16 A {rid}", qr_a), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T16 asset A created")
    asset_t16_a = resp.json
    resp = http(
        "POST", assets_t16_path, asset_payload(f"Asset T16 B {rid}", qr_b), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T16 asset B created")
    asset_t16_b = resp.json

    # Non-member actor for authorization checks (no membership anywhere).
    other_actor = f"e2e-t16-other-{rid}"
    other_token = ensure_actor_token(other_actor)

    notifications_path = f"/v1/tenants/{tenant_t16}/factories/{factory_t16}/notifications"

    # Ticket creation enqueues exactly one ticket.new notification in the
    # same transaction; a replay of the same event enqueues nothing new.
    e_new = f"{prefix}-t16-new"
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t16}/factories/{factory_t16}/tickets",
        ticket_payload(e_new, asset_t16_a["id"], "operator_reporter", ts(7000), f"{prefix}-t16-op"),
    )
    CHECKS.eq(resp.status, 201, "T16 ticket created")
    ticket_t16 = resp.json["ticket"]["id"]

    resp = http("GET", notifications_path, token=admin_token)
    CHECKS.eq(resp.status, 200, "T16 notifications list status")
    CHECKS.eq(set(resp.json.keys()), {"notifications", "next_cursor"}, "T16 notifications shape")
    rows = resp.json["notifications"]
    CHECKS.eq(len(rows), 1, "T16 one ticket.new row after creation")
    row = rows[0]
    CHECKS.eq(set(row.keys()), {
        "outbox_id", "event_id", "purpose", "tenant_id", "factory_id", "ticket_id",
        "cycle_no", "recipient", "state", "attempt_count", "next_attempt_at",
        "last_error", "created_at", "updated_at",
    }, "T16 notification record shape")
    CHECKS.eq(row["event_id"], e_new, "T16 notification event_id")
    CHECKS.eq(row["purpose"], "ticket.new", "T16 notification purpose")
    CHECKS.eq(row["ticket_id"], ticket_t16, "T16 notification ticket_id")
    CHECKS.eq(row["cycle_no"], 1, "T16 notification cycle_no")
    CHECKS.eq(row["state"], "pending", "T16 notification initial state")
    CHECKS.eq(row["recipient"], None, "T16 notification recipient unresolved")
    CHECKS.eq(row["attempt_count"], 0, "T16 notification attempt_count")
    CHECKS.eq(row["next_attempt_at"], None, "T16 notification next_attempt_at")
    CHECKS.eq(row["last_error"], None, "T16 notification last_error")

    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t16}/factories/{factory_t16}/tickets",
        ticket_payload(e_new, asset_t16_a["id"], "operator_reporter", ts(7000), f"{prefix}-t16-op"),
    )
    CHECKS.eq(resp.status, 200, "T16 create replay status")
    CHECKS.eq(resp.json.get("replayed"), True, "T16 create replay flag")
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM notification_outbox "
            f"WHERE tenant_id = '{tenant_t16}' AND factory_id = '{factory_t16}'"
        ),
        "1",
        "T16 replay does not enqueue a second row",
    )

    # Rejected transitions are ledgered but never enqueue notifications.
    e_reject = f"{prefix}-t16-reject"
    resp = post_transition(
        tenant_t16,
        factory_t16,
        ticket_t16,
        trans_payload(
            e_reject,
            "ticket.acknowledged",
            "operator_reporter",
            "New",
            1,
            ts(7010),
            f"{prefix}-t16-op",
        ),
    )
    assert_error(resp, 403, "role_not_allowed", "T16 operator cannot acknowledge")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM notification_outbox WHERE event_id = '{e_reject}'"),
        "0",
        "T16 rejected transition enqueues no notification",
    )

    # Acknowledge/resolve enqueue nothing; Still Down re-arms ticket.reopened.
    e_ack = f"{prefix}-t16-ack"
    resp = post_transition(
        tenant_t16,
        factory_t16,
        ticket_t16,
        trans_payload(
            e_ack,
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            ts(7020),
            f"{prefix}-t16-sup",
        ),
    )
    CHECKS.eq(resp.status, 200, "T16 acknowledge applied")
    e_resolve = f"{prefix}-t16-resolve"
    resp = post_transition(
        tenant_t16,
        factory_t16,
        ticket_t16,
        trans_payload(
            e_resolve,
            "ticket.resolved",
            "supervisor_technician",
            "Acknowledged",
            1,
            ts(7030),
            f"{prefix}-t16-sup",
        ),
    )
    CHECKS.eq(resp.status, 200, "T16 resolve applied")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM notification_outbox WHERE event_id = '{e_ack}'"),
        "0",
        "T16 acknowledge enqueues no notification",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM notification_outbox WHERE event_id = '{e_resolve}'"),
        "0",
        "T16 resolve enqueues no notification",
    )

    e_still = f"{prefix}-t16-still"
    resp = post_transition(
        tenant_t16,
        factory_t16,
        ticket_t16,
        trans_payload(
            e_still,
            "ticket.still_down",
            "operator_reporter",
            "Resolved",
            1,
            ts(7040),
            f"{prefix}-t16-op",
        ),
    )
    CHECKS.eq(resp.status, 200, "T16 still_down applied")
    CHECKS.eq(
        psql(
            "SELECT purpose || '|' || state || '|' || cycle_no "
            f"FROM notification_outbox WHERE event_id = '{e_still}'"
        ),
        "ticket.reopened|pending|2",
        "T16 still_down enqueues ticket.reopened for the new cycle",
    )

    # A second ticket on the same asset after QR replacement still works.
    qr_a_replacement = f"qr-t16-a-replacement-{rid}"
    resp = http(
        "PATCH",
        f"{assets_t16_path}/{asset_t16_a['id']}",
        {"qr_code": qr_a_replacement},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T16 QR replacement status")
    replaced = resp.json
    CHECKS.eq(replaced["id"], asset_t16_a["id"], "T16 QR replacement keeps asset id")
    CHECKS.eq(replaced["qr_code"], qr_a_replacement, "T16 QR replacement updates qr_code")
    CHECKS.eq(replaced["name"], asset_t16_a["name"], "T16 QR replacement keeps name")
    CHECKS.eq(replaced["created_at"], asset_t16_a["created_at"], "T16 QR replacement keeps created_at")

    e_new2 = f"{prefix}-t16-new2"
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t16}/factories/{factory_t16}/tickets",
        ticket_payload(e_new2, asset_t16_a["id"], "operator_reporter", ts(7050), f"{prefix}-t16-op"),
    )
    CHECKS.eq(resp.status, 201, "T16 ticket on replaced-QR asset created")
    ticket_t16_2 = resp.json["ticket"]["id"]

    expected_notifications = psql(
        "SELECT event_id FROM notification_outbox "
        f"WHERE tenant_id = '{tenant_t16}' AND factory_id = '{factory_t16}' "
        "ORDER BY created_at DESC, outbox_id DESC"
    ).splitlines()
    CHECKS.eq(len(expected_notifications), 3, "T16 factory has three notification rows")

    # Filters, ordering, and keyset pagination.
    resp = http("GET", notifications_path, token=admin_token)
    CHECKS.eq(
        [r["event_id"] for r in resp.json["notifications"]],
        expected_notifications,
        "T16 notifications order matches keyset",
    )
    resp = http("GET", f"{notifications_path}?state=pending", token=admin_token)
    CHECKS.eq(
        [r["event_id"] for r in resp.json["notifications"]],
        expected_notifications,
        "T16 state filter pending",
    )
    resp = http("GET", f"{notifications_path}?state=sent", token=admin_token)
    CHECKS.eq(resp.json["notifications"], [], "T16 state filter sent is empty")
    CHECKS.eq(resp.json["next_cursor"], None, "T16 empty page cursor null")
    resp = http("GET", f"{notifications_path}?ticket_id={ticket_t16}", token=admin_token)
    CHECKS.eq(
        [r["event_id"] for r in resp.json["notifications"]],
        [e for e in expected_notifications if e in (e_new, e_still)],
        "T16 ticket filter",
    )
    resp = http("GET", f"{notifications_path}?limit=2", token=admin_token)
    CHECKS.eq(
        [r["event_id"] for r in resp.json["notifications"]],
        expected_notifications[:2],
        "T16 notifications page 1",
    )
    notif_cursor = resp.json["next_cursor"]
    CHECKS.ok(
        isinstance(notif_cursor, str) and notif_cursor.startswith("v1."),
        "T16 notifications cursor",
    )
    resp = http(
        "GET",
        f"{notifications_path}?limit=2&cursor={urllib.parse.quote(notif_cursor)}",
        token=admin_token,
    )
    CHECKS.eq(
        [r["event_id"] for r in resp.json["notifications"]],
        expected_notifications[2:],
        "T16 notifications page 2",
    )
    CHECKS.eq(resp.json["next_cursor"], None, "T16 notifications last page cursor null")

    for label, query in [
        ("invalid state", "state=Pending"),
        ("invalid ticket_id", "ticket_id=not-a-uuid"),
        ("limit zero", "limit=0"),
        ("bad cursor", "cursor=bad"),
        ("unknown param", "foo=1"),
    ]:
        resp = http("GET", f"{notifications_path}?{query}", token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T16 notifications {label}")

    # Authorization and scoping for notification reads.
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_t16}/factories/{factory_t16}/tickets",
        token=other_token,
    )
    assert_error(resp, 403, "forbidden", "T16 non-member ticket list denied")
    resp = http("GET", notifications_path, token=other_token)
    assert_error(resp, 403, "forbidden", "T16 non-member notifications denied")
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_t16}/factories/{uuid.uuid4()}/notifications",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T16 notifications unknown factory")
    resp = http(
        "GET",
        f"/v1/tenants/{uuid.uuid4()}/factories/{factory_t16}/notifications",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T16 notifications wrong tenant")

    # QR replacement edge cases.
    resp = http(
        "GET",
        f"{assets_t16_path}/by-qr?qr_code={urllib.parse.quote(qr_a)}",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T16 old QR no longer resolves")
    resp = http(
        "GET",
        f"{assets_t16_path}/by-qr?qr_code={urllib.parse.quote(qr_a_replacement)}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T16 replacement QR resolves")
    CHECKS.eq(resp.json, replaced, "T16 replacement QR returns updated record")
    resp = http(
        "PATCH",
        f"{assets_t16_path}/{asset_t16_a['id']}",
        {"qr_code": qr_a_replacement},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T16 QR re-replacement with same value is idempotent")
    CHECKS.eq(resp.json, replaced, "T16 QR re-replacement returns same record")
    resp = http(
        "PATCH",
        f"{assets_t16_path}/{asset_t16_a['id']}",
        {"qr_code": qr_b},
        token=admin_token,
    )
    assert_error(resp, 409, "qr_code_conflict", "T16 QR replacement conflict")
    resp = http(
        "PATCH",
        f"{assets_t16_path}/{asset_t16_a['id']}",
        {"qr_code": f"  {qr_a_replacement}  "},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T16 QR replacement trims input")
    CHECKS.eq(resp.json["qr_code"], qr_a_replacement, "T16 trimmed replacement stored")
    for label, payload in [
        ("missing qr_code", {}),
        ("empty qr_code", {"qr_code": "   "}),
        ("overlong qr_code", {"qr_code": "A" * 201}),
        ("unknown field", {"qr_code": qr_a_replacement, "name": "x"}),
    ]:
        resp = http(
            "PATCH", f"{assets_t16_path}/{asset_t16_a['id']}", payload, token=admin_token
        )
        assert_error(resp, 400, "invalid_request", f"T16 QR replacement {label}")
    resp = http(
        "PATCH",
        f"{assets_t16_path}/{asset_t16_a['id']}",
        {"qr_code": f"qr-t16-c-{rid}"},
        token=other_token,
    )
    assert_error(resp, 403, "forbidden", "T16 QR replacement requires admin")
    resp = http(
        "PATCH",
        f"{assets_t16_path}/{uuid.uuid4()}",
        {"qr_code": f"qr-t16-d-{rid}"},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T16 QR replacement unknown asset")
    resp = http(
        "PATCH",
        f"/v1/tenants/{tenant_t16}/factories/{factory_t16_b}/assets/{asset_t16_a['id']}",
        {"qr_code": f"qr-t16-e-{rid}"},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T16 QR replacement cross-factory asset")

    # Database-level invariants for the notification outbox.
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM pg_indexes WHERE indexname IN ("
            "'notification_outbox_dedupe_uidx',"
            "'idx_notification_outbox_scope_created',"
            "'idx_notification_outbox_state')"
        ),
        "3",
        "T16 notification outbox indexes exist",
    )
    dup_attempt = psql_expect_error(
        "INSERT INTO notification_outbox "
        "(outbox_id, event_id, purpose, tenant_id, factory_id, ticket_id, cycle_no, created_at, updated_at) "
        f"VALUES ('{uuid.uuid4()}', '{e_new}', 'ticket.new', "
        f"'{tenant_t16}', '{factory_t16}', '{ticket_t16}', 1, now(), now())"
    )
    CHECKS.ok(
        dup_attempt.returncode != 0
        and "notification_outbox_dedupe_uidx" in (dup_attempt.stderr or ""),
        "T16 dedupe key rejects a second row",
    )
    fk_attempt = psql_expect_error(
        "INSERT INTO notification_outbox "
        "(outbox_id, event_id, purpose, tenant_id, factory_id, ticket_id, cycle_no, created_at, updated_at) "
        f"VALUES ('{uuid.uuid4()}', '{prefix}-t16-unknown-event', 'ticket.new', "
        f"'{tenant_t16}', '{factory_t16}', '{ticket_t16}', 1, now(), now())"
    )
    CHECKS.ok(
        fk_attempt.returncode != 0
        and "notification_outbox_event_id_fkey" in (fk_attempt.stderr or ""),
        "T16 outbox rows require a ledgered event",
    )
    state_attempt = psql_expect_error(
        "INSERT INTO notification_outbox "
        "(outbox_id, event_id, purpose, tenant_id, factory_id, ticket_id, cycle_no, state, created_at, updated_at) "
        f"VALUES ('{uuid.uuid4()}', '{e_new2}', 'ticket.reopened', "
        f"'{tenant_t16}', '{factory_t16}', '{ticket_t16_2}', 1, 'bogus', now(), now())"
    )
    CHECKS.ok(
        state_attempt.returncode != 0
        and "notification_outbox_state_check" in (state_attempt.stderr or ""),
        "T16 outbox state CHECK rejects unknown states",
    )

    # ------------------------------------------------------------------ 17
    section("17. Owner-summary ticket metrics read API")

    admin_token = bootstrap_admin()
    resp = http(
        "POST", "/v1/tenants", tenant_payload(f"Tenant T17 {rid}"), token=admin_token
    )
    CHECKS.eq(resp.status, 201, "T17 tenant created")
    tenant_t17 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t17}/factories",
        factory_payload(f"Factory T17 A {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T17 factory A created")
    factory_t17 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t17}/factories",
        factory_payload(f"Factory T17 B {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T17 empty factory B created")
    factory_t17_b = resp.json["id"]

    assets_t17_path = f"/v1/tenants/{tenant_t17}/factories/{factory_t17}/assets"
    t17_asset_ids = []
    for label in ("A1", "A2", "A3"):
        resp = http(
            "POST",
            assets_t17_path,
            asset_payload(f"Asset T17 {label} {rid}", f"qr-t17-{label}-{rid}"),
            token=admin_token,
        )
        CHECKS.eq(resp.status, 201, f"T17 asset {label} created")
        t17_asset_ids.append(resp.json["id"])
    asset_t17_1, asset_t17_2, asset_t17_3 = t17_asset_ids

    tickets_t17_path = f"/v1/tenants/{tenant_t17}/factories/{factory_t17}/tickets"
    op_id = f"{prefix}-t17-op"
    sup_id = f"{prefix}-t17-sup"

    # Ticket A (asset 1): full happy path -> Verified (closed).
    resp = http("POST", tickets_t17_path, ticket_payload(f"{prefix}-t17-a", asset_t17_1, "operator_reporter", ts(7000), op_id))
    CHECKS.eq(resp.status, 201, "T17 ticket A created")
    ticket_a = resp.json["ticket"]["id"]
    resp = post_transition(tenant_t17, factory_t17, ticket_a, trans_payload(f"{prefix}-t17-a-ack", "ticket.acknowledged", "supervisor_technician", "New", 1, ts(7060), sup_id))
    CHECKS.eq(resp.status, 200, "T17 ticket A acknowledged")
    resp = post_transition(tenant_t17, factory_t17, ticket_a, trans_payload(f"{prefix}-t17-a-res", "ticket.resolved", "supervisor_technician", "Acknowledged", 1, ts(7120), sup_id))
    CHECKS.eq(resp.status, 200, "T17 ticket A resolved")
    resp = post_transition(tenant_t17, factory_t17, ticket_a, trans_payload(f"{prefix}-t17-a-ver", "ticket.verified", "operator_reporter", "Resolved", 1, ts(7180), op_id))
    CHECKS.eq(resp.status, 200, "T17 ticket A verified")

    # Ticket B (asset 2): ack + resolve, then Still Down opens cycle 2 (unacknowledged).
    resp = http("POST", tickets_t17_path, ticket_payload(f"{prefix}-t17-b", asset_t17_2, "operator_reporter", ts(7005), op_id))
    CHECKS.eq(resp.status, 201, "T17 ticket B created")
    ticket_b = resp.json["ticket"]["id"]
    resp = post_transition(tenant_t17, factory_t17, ticket_b, trans_payload(f"{prefix}-t17-b-ack", "ticket.acknowledged", "supervisor_technician", "New", 1, ts(7035), sup_id))
    CHECKS.eq(resp.status, 200, "T17 ticket B acknowledged")
    resp = post_transition(tenant_t17, factory_t17, ticket_b, trans_payload(f"{prefix}-t17-b-res", "ticket.resolved", "supervisor_technician", "Acknowledged", 1, ts(7095), sup_id))
    CHECKS.eq(resp.status, 200, "T17 ticket B resolved")
    resp = post_transition(tenant_t17, factory_t17, ticket_b, trans_payload(f"{prefix}-t17-b-still", "ticket.still_down", "operator_reporter", "Resolved", 1, ts(7150), op_id))
    CHECKS.eq(resp.status, 200, "T17 ticket B still down")

    # Ticket C (asset 3): left New (unacknowledged).
    resp = http("POST", tickets_t17_path, ticket_payload(f"{prefix}-t17-c", asset_t17_3, "operator_reporter", ts(7010), op_id))
    CHECKS.eq(resp.status, 201, "T17 ticket C created")

    # Ticket D (asset 2 again): second breakdown cycle on the same asset.
    resp = http("POST", tickets_t17_path, ticket_payload(f"{prefix}-t17-d", asset_t17_2, "operator_reporter", ts(7160), op_id))
    CHECKS.eq(resp.status, 201, "T17 ticket D created")

    # Ticket E (asset 1 again): acknowledged, awaiting resolution.
    resp = http("POST", tickets_t17_path, ticket_payload(f"{prefix}-t17-e", asset_t17_1, "operator_reporter", ts(7170), op_id))
    CHECKS.eq(resp.status, 201, "T17 ticket E created")
    ticket_e = resp.json["ticket"]["id"]
    resp = post_transition(tenant_t17, factory_t17, ticket_e, trans_payload(f"{prefix}-t17-e-ack", "ticket.acknowledged", "supervisor_technician", "New", 1, ts(7200), sup_id))
    CHECKS.eq(resp.status, 200, "T17 ticket E acknowledged")

    summary_path = f"/v1/tenants/{tenant_t17}/factories/{factory_t17}/reports/summary"
    as_of_t17 = ts(7400)
    window_from_t17 = utc_stamp(BASE_TIME + timedelta(seconds=7400 - 86400))

    expected_summary = {
        "tenant_id": tenant_t17,
        "factory_id": factory_t17,
        "as_of": as_of_t17,
        "lookback_days": 1,
        "window_from": window_from_t17,
        # A c1 = 60s, B c1 = 30s, E c1 = 30s -> median 30; B c2/C/D unacknowledged.
        "acknowledgement_time_seconds": {"count": 3, "median_seconds": 30, "unacknowledged_cycles": 3},
        # A c1 = 120s, B c1 = 90s -> median 105.
        "resolution_time_seconds": {"count": 2, "median_seconds": 105},
        # Open: B c2 (250s), C (390s), D (240s), E (230s) -> median 245, oldest 390.
        "open_tickets": {
            "count": 4,
            "median_age_seconds": 245,
            "oldest_age_seconds": 390,
            "by_status": {"new": 2, "acknowledged": 1, "resolved": 0, "reopened": 1},
        },
        "closed_tickets": 1,
        # Asset 1: E after A. Asset 2: B c2 and D after B c1. -> 3 repeats, 3 tickets, 2 assets.
        "repeat_breakdowns": {"count": 3, "affected_tickets": 3, "affected_assets": 2},
        "pm_overdue": {"count": 0, "oldest_days_overdue": None},
        "pm_completion": {
            "due_count": 0,
            "completed_count": 0,
            "on_time_completed_count": 0,
            "completion_rate": None,
            "on_time_rate": None,
        },
        # Six lifecycle notifications were enqueued with no configured recipient.
        "delivery": {
            "failed_permanent": 0,
            "retrying": 0,
            "blocked": 0,
            "unaddressed": 6,
            "recovered": 0,
        },
        "escalations": {"fired": 0, "failed_permanent": 0, "recovered": 0},
    }

    resp = http(
        "GET",
        f"{summary_path}?lookback_days=1&as_of={urllib.parse.quote(as_of_t17)}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T17 summary status")
    CHECKS.eq(resp.json, expected_summary, "T17 summary exact metrics")

    resp_again = http(
        "GET",
        f"{summary_path}?lookback_days=1&as_of={urllib.parse.quote(as_of_t17)}",
        token=admin_token,
    )
    CHECKS.eq(resp_again.status, 200, "T17 summary repeat call status")
    CHECKS.eq(resp_again.json, expected_summary, "T17 summary is deterministic")

    op_token = ensure_actor_token(op_id)
    resp = http("GET", f"{summary_path}?lookback_days=1&as_of={urllib.parse.quote(as_of_t17)}", token=op_token)
    CHECKS.eq(resp.status, 200, "T17 member reads summary")
    CHECKS.eq(resp.json, expected_summary, "T17 member sees the same metrics")

    # Default as_of (server now): counts and medians are unchanged; ages are
    # measured to the server clock instead.
    resp = http("GET", f"{summary_path}?lookback_days=1", token=admin_token)
    CHECKS.eq(resp.status, 200, "T17 summary default as_of status")
    default_body = resp.json
    CHECKS.eq(default_body["lookback_days"], 1, "T17 default as_of lookback echo")
    CHECKS.ok(isinstance(default_body["as_of"], str) and default_body["as_of"].endswith("Z"), "T17 default as_of is RFC 3339 UTC")
    CHECKS.eq(default_body["acknowledgement_time_seconds"], expected_summary["acknowledgement_time_seconds"], "T17 default as_of ack metrics")
    CHECKS.eq(default_body["resolution_time_seconds"], expected_summary["resolution_time_seconds"], "T17 default as_of resolution metrics")
    CHECKS.eq(default_body["closed_tickets"], 1, "T17 default as_of closed count")
    CHECKS.eq(default_body["repeat_breakdowns"], expected_summary["repeat_breakdowns"], "T17 default as_of repeat metrics")
    CHECKS.eq(default_body["open_tickets"]["count"], 4, "T17 default as_of open count")
    CHECKS.eq(default_body["open_tickets"]["by_status"], expected_summary["open_tickets"]["by_status"], "T17 default as_of open statuses")
    parsed_as_of = datetime.fromisoformat(default_body["as_of"].replace("Z", "+00:00"))
    parsed_from = datetime.fromisoformat(default_body["window_from"].replace("Z", "+00:00"))
    CHECKS.eq(int((parsed_as_of - parsed_from).total_seconds()), 86400, "T17 window length is lookback_days")

    # Empty factory: zero counts with null medians and a fixed shape.
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_t17}/factories/{factory_t17_b}/reports/summary"
        f"?lookback_days=7&as_of={urllib.parse.quote(as_of_t17)}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T17 empty factory summary status")
    CHECKS.eq(
        resp.json,
        {
            "tenant_id": tenant_t17,
            "factory_id": factory_t17_b,
            "as_of": as_of_t17,
            "lookback_days": 7,
            "window_from": utc_stamp(BASE_TIME + timedelta(seconds=7400 - 7 * 86400)),
            "acknowledgement_time_seconds": {"count": 0, "median_seconds": None, "unacknowledged_cycles": 0},
            "resolution_time_seconds": {"count": 0, "median_seconds": None},
            "open_tickets": {
                "count": 0,
                "median_age_seconds": None,
                "oldest_age_seconds": None,
                "by_status": {"new": 0, "acknowledged": 0, "resolved": 0, "reopened": 0},
            },
            "closed_tickets": 0,
            "repeat_breakdowns": {"count": 0, "affected_tickets": 0, "affected_assets": 0},
            "pm_overdue": {"count": 0, "oldest_days_overdue": None},
            "pm_completion": {
                "due_count": 0,
                "completed_count": 0,
                "on_time_completed_count": 0,
                "completion_rate": None,
                "on_time_rate": None,
            },
            "delivery": {
                "failed_permanent": 0,
                "retrying": 0,
                "blocked": 0,
                "unaddressed": 0,
                "recovered": 0,
            },
            "escalations": {"fired": 0, "failed_permanent": 0, "recovered": 0},
        },
        "T17 empty factory summary exact shape",
    )

    # Authorization and scoping.
    out_token = ensure_actor_token(f"{prefix}-t17-out")
    resp = http("GET", f"{summary_path}?lookback_days=1", token=out_token)
    assert_error(resp, 403, "forbidden", "T17 non-member summary denied")
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_t17}/factories/{uuid.uuid4()}/reports/summary?lookback_days=1",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T17 summary unknown factory")
    resp = http(
        "GET",
        f"/v1/tenants/{uuid.uuid4()}/factories/{factory_t17}/reports/summary?lookback_days=1",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T17 summary wrong tenant")

    # Strict query validation.
    for label, query in [
        ("missing lookback_days", ""),
        ("missing lookback_days with as_of", f"as_of={urllib.parse.quote(as_of_t17)}"),
        ("lookback zero", "lookback_days=0"),
        ("lookback over max", "lookback_days=3651"),
        ("lookback not integer", "lookback_days=abc"),
        ("as_of without offset", "lookback_days=1&as_of=2026-12-30T12:00:00"),
        ("as_of garbage", "lookback_days=1&as_of=not-a-time"),
        ("unknown param", "lookback_days=1&foo=1"),
    ]:
        resp = http("GET", f"{summary_path}?{query}", token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T17 summary {label}")

    # ------------------------------------------------------------------ 18
    section("18. Notification and escalation configuration")

    admin_token = bootstrap_admin()
    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant T18 {rid}"), token=admin_token)
    CHECKS.eq(resp.status, 201, "T18 tenant created")
    tenant_t18 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t18}/factories",
        factory_payload(f"Factory T18 A {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T18 factory A created")
    factory_t18 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t18}/factories",
        factory_payload(f"Factory T18 B {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T18 factory B created (unconfigured)")
    factory_t18_b = resp.json["id"]

    t18_base_a = f"/v1/tenants/{tenant_t18}/factories/{factory_t18}"
    t18_base_b = f"/v1/tenants/{tenant_t18}/factories/{factory_t18_b}"
    t18_recipients = f"{t18_base_a}/notifications/recipients"

    op_id = f"{prefix}-t18-op"
    sup_id = f"{prefix}-t18-sup"
    op_b_id = f"{prefix}-t18-opb"
    op_token = ensure_actor_token(op_id)
    ensure_membership(tenant_t18, factory_t18, op_id, "operator_reporter")
    sup_token = ensure_actor_token(sup_id)
    ensure_membership(tenant_t18, factory_t18, sup_id, "supervisor_technician")
    op_b_token = ensure_actor_token(op_b_id)
    ensure_membership(tenant_t18, factory_t18_b, op_b_id, "operator_reporter")
    out_token = ensure_actor_token(f"{prefix}-t18-out")

    # Recipient rows: two for ticket.new, one for ticket.reopened, one for
    # escalation. Destinations are synthetic per-run values.
    t18_tag = uuid.uuid4().hex[:8]
    dest_new_1 = f"+9191{t18_tag}1"
    dest_new_2 = f"+9191{t18_tag}2"
    dest_reopened_1 = f"+9191{t18_tag}5"
    dest_escalation_1 = f"+9191{t18_tag}9"

    for label, purpose, dest in [
        ("new-1", "ticket.new", dest_new_1),
        ("new-2", "ticket.new", dest_new_2),
        ("reopened-1", "ticket.reopened", dest_reopened_1),
        ("escalation-1", "escalation", dest_escalation_1),
    ]:
        resp = http(
            "POST",
            t18_recipients,
            {"purpose": purpose, "destination": dest, "display_name": f"T18 {label}"},
            token=admin_token,
        )
        CHECKS.eq(resp.status, 201, f"T18 recipient {label} created")
        CHECKS.eq(resp.json["purpose"], purpose, f"T18 recipient {label} purpose echo")
        CHECKS.eq(resp.json["channel"], "whatsapp", f"T18 recipient {label} channel")
        CHECKS.eq(resp.json["destination"], dest, f"T18 recipient {label} destination echo")
        CHECKS.eq(resp.json["display_name"], f"T18 {label}", f"T18 recipient {label} name echo")
        CHECKS.ok(resp.json["is_active"] is True, f"T18 recipient {label} active")

    # Uniqueness is per (factory, purpose, destination): the same destination
    # may serve a different purpose.
    resp = http(
        "POST",
        t18_recipients,
        {"purpose": "escalation", "destination": dest_new_1},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T18 escalation recipient reuses ticket.new destination")
    escalation_reuse_id = resp.json["recipient_id"]
    resp = http(
        "POST",
        t18_recipients,
        {"purpose": "ticket.new", "destination": dest_new_1},
        token=admin_token,
    )
    assert_error(resp, 409, "recipient_conflict", "T18 duplicate recipient rejected")

    for label, body in [
        ("bad purpose", {"purpose": "ticket.verified", "destination": dest_new_1}),
        ("blank destination", {"purpose": "ticket.new", "destination": "   "}),
        ("missing purpose", {"destination": dest_new_1}),
        ("unknown field", {"purpose": "ticket.new", "destination": dest_new_1, "extra": 1}),
    ]:
        resp = http("POST", t18_recipients, body, token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T18 recipient {label}")

    resp = http(
        "POST",
        t18_recipients,
        {"purpose": "ticket.new", "destination": f"+9191{t18_tag}x"},
        token=op_token,
    )
    assert_error(resp, 403, "forbidden", "T18 non-admin recipient create denied")
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t18}/factories/{uuid.uuid4()}/notifications/recipients",
        {"purpose": "ticket.new", "destination": f"+9191{t18_tag}y"},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T18 recipient unknown factory")

    resp = http("GET", t18_recipients, token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 recipients list status")
    listed = [(r["purpose"], r["destination"]) for r in resp.json["recipients"]]
    CHECKS.eq(
        listed,
        sorted(
            [
                ("escalation", dest_new_1),
                ("escalation", dest_escalation_1),
                ("ticket.new", dest_new_1),
                ("ticket.new", dest_new_2),
                ("ticket.reopened", dest_reopened_1),
            ]
        ),
        "T18 recipients list content and order",
    )
    resp = http("GET", t18_recipients, token=op_token)
    CHECKS.eq(resp.status, 200, "T18 member reads recipients")
    resp = http("GET", t18_recipients, token=out_token)
    assert_error(resp, 403, "forbidden", "T18 non-member recipients denied")
    resp = http("GET", f"{t18_base_b}/notifications/recipients", token=op_token)
    assert_error(resp, 403, "forbidden", "T18 factory B recipients isolated from A member")
    resp = http("GET", f"{t18_base_b}/notifications/recipients", token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 factory B recipients status")
    CHECKS.eq(resp.json["recipients"], [], "T18 factory B has no recipients")

    resp = http("DELETE", f"{t18_recipients}/{escalation_reuse_id}", token=op_token)
    assert_error(resp, 403, "forbidden", "T18 non-admin recipient delete denied")
    resp = http("DELETE", f"{t18_recipients}/{escalation_reuse_id}", token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 recipient deleted")
    CHECKS.eq(resp.json, {"removed": True}, "T18 recipient delete body")
    resp = http("DELETE", f"{t18_recipients}/{escalation_reuse_id}", token=admin_token)
    assert_error(resp, 404, "not_found", "T18 second recipient delete is 404")
    resp = http("DELETE", f"{t18_recipients}/{uuid.uuid4()}", token=admin_token)
    assert_error(resp, 404, "not_found", "T18 delete unknown recipient is 404")

    # Escalation settings: 404 until configured, then upsert in place.
    resp = http("GET", f"{t18_base_a}/escalation-settings", token=admin_token)
    assert_error(resp, 404, "not_found", "T18 escalation settings unset is 404")
    resp = http(
        "PUT",
        f"{t18_base_a}/escalation-settings",
        {"threshold_minutes": 30, "enabled": True},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T18 escalation settings created")
    CHECKS.eq(resp.json["threshold_minutes"], 30, "T18 escalation threshold echo")
    CHECKS.ok(resp.json["enabled"] is True, "T18 escalation enabled echo")
    CHECKS.eq(resp.json["tenant_id"], tenant_t18, "T18 escalation tenant echo")
    CHECKS.eq(resp.json["factory_id"], factory_t18, "T18 escalation factory echo")
    CHECKS.eq(resp.json["created_at"], resp.json["updated_at"], "T18 first upsert timestamps equal")

    resp = http(
        "PUT",
        f"{t18_base_a}/escalation-settings",
        {"threshold_minutes": 45, "enabled": False},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T18 escalation settings updated")
    CHECKS.eq(resp.json["threshold_minutes"], 45, "T18 escalation threshold updated")
    CHECKS.ok(resp.json["enabled"] is False, "T18 escalation disabled flag")
    t18_updated_at = datetime.fromisoformat(resp.json["updated_at"].replace("Z", "+00:00"))
    t18_created_at = datetime.fromisoformat(resp.json["created_at"].replace("Z", "+00:00"))
    CHECKS.ok(t18_updated_at > t18_created_at, "T18 upsert bumps updated_at")

    resp = http("GET", f"{t18_base_a}/escalation-settings", token=op_token)
    CHECKS.eq(resp.status, 200, "T18 member reads escalation settings")
    CHECKS.eq(resp.json["threshold_minutes"], 45, "T18 escalation settings persist")
    resp = http("GET", f"{t18_base_a}/escalation-settings", token=out_token)
    assert_error(resp, 403, "forbidden", "T18 non-member escalation settings denied")
    resp = http("GET", f"{t18_base_b}/escalation-settings", token=admin_token)
    assert_error(resp, 404, "not_found", "T18 factory B escalation settings unset")

    for label, body in [
        ("threshold zero", {"threshold_minutes": 0, "enabled": True}),
        ("threshold over max", {"threshold_minutes": 10081, "enabled": True}),
        ("threshold not integer", {"threshold_minutes": "abc", "enabled": True}),
        ("missing enabled", {"threshold_minutes": 30}),
        ("unknown field", {"threshold_minutes": 30, "enabled": True, "extra": 1}),
    ]:
        resp = http("PUT", f"{t18_base_a}/escalation-settings", body, token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T18 escalation settings {label}")
    resp = http(
        "PUT",
        f"{t18_base_a}/escalation-settings",
        {"threshold_minutes": 30, "enabled": True},
        token=op_token,
    )
    assert_error(resp, 403, "forbidden", "T18 non-admin escalation settings denied")
    resp = http(
        "PUT",
        f"/v1/tenants/{tenant_t18}/factories/{uuid.uuid4()}/escalation-settings",
        {"threshold_minutes": 30, "enabled": True},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T18 escalation settings unknown factory")

    # Business hours: full-set replacement, ordered by ISO weekday.
    resp = http("GET", f"{t18_base_a}/business-hours", token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 business hours empty status")
    CHECKS.eq(resp.json, {"business_hours": []}, "T18 business hours initially empty")

    t18_hours = [
        {"day_of_week": day, "start_minute": 540, "end_minute": 1080} for day in range(1, 6)
    ]
    resp = http("PUT", f"{t18_base_a}/business-hours", {"entries": t18_hours}, token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 business hours replaced")
    CHECKS.eq(resp.json, {"business_hours": t18_hours}, "T18 business hours echo")
    resp = http("GET", f"{t18_base_a}/business-hours", token=op_token)
    CHECKS.eq(resp.status, 200, "T18 member reads business hours")
    CHECKS.eq(resp.json, {"business_hours": t18_hours}, "T18 business hours persist")

    for label, entries in [
        ("day zero", [{"day_of_week": 0, "start_minute": 540, "end_minute": 1080}]),
        ("day eight", [{"day_of_week": 8, "start_minute": 540, "end_minute": 1080}]),
        ("start too late", [{"day_of_week": 1, "start_minute": 1440, "end_minute": 1440}]),
        ("end zero", [{"day_of_week": 1, "start_minute": 0, "end_minute": 0}]),
        ("end past midnight", [{"day_of_week": 1, "start_minute": 0, "end_minute": 1441}]),
        ("empty window", [{"day_of_week": 1, "start_minute": 600, "end_minute": 600}]),
        ("reversed window", [{"day_of_week": 1, "start_minute": 1080, "end_minute": 540}]),
        (
            "duplicate day",
            [
                {"day_of_week": 2, "start_minute": 540, "end_minute": 1080},
                {"day_of_week": 2, "start_minute": 600, "end_minute": 1200},
            ],
        ),
    ]:
        resp = http("PUT", f"{t18_base_a}/business-hours", {"entries": entries}, token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T18 business hours {label}")
    resp = http("PUT", f"{t18_base_a}/business-hours", {}, token=admin_token)
    assert_error(resp, 400, "invalid_request", "T18 business hours missing entries")

    resp = http("PUT", f"{t18_base_a}/business-hours", {"entries": []}, token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 business hours cleared")
    CHECKS.eq(resp.json, {"business_hours": []}, "T18 business hours clear echo")
    resp = http("PUT", f"{t18_base_a}/business-hours", {"entries": t18_hours}, token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 business hours restored")
    resp = http("PUT", f"{t18_base_a}/business-hours", {"entries": t18_hours}, token=op_token)
    assert_error(resp, 403, "forbidden", "T18 non-admin business hours denied")
    resp = http("GET", f"{t18_base_a}/business-hours", token=out_token)
    assert_error(resp, 403, "forbidden", "T18 non-member business hours denied")
    resp = http(
        "PUT",
        f"/v1/tenants/{tenant_t18}/factories/{uuid.uuid4()}/business-hours",
        {"entries": t18_hours},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T18 business hours unknown factory")

    # Holidays: factory-local dates with strict YYYY-MM-DD validation.
    resp = http("GET", f"{t18_base_a}/holidays", token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 holidays empty status")
    CHECKS.eq(resp.json, {"holidays": []}, "T18 holidays initially empty")

    resp = http(
        "POST",
        f"{t18_base_a}/holidays",
        {"holiday_date": "2027-01-26", "note": "Republic Day"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T18 holiday created")
    CHECKS.eq(resp.json["holiday_date"], "2027-01-26", "T18 holiday date echo")
    CHECKS.eq(resp.json["note"], "Republic Day", "T18 holiday note echo")
    resp = http("POST", f"{t18_base_a}/holidays", {"holiday_date": "2027-01-26"}, token=admin_token)
    assert_error(resp, 409, "holiday_conflict", "T18 duplicate holiday rejected")
    resp = http("POST", f"{t18_base_a}/holidays", {"holiday_date": "2027-10-02", "note": ""}, token=admin_token)
    CHECKS.eq(resp.status, 201, "T18 second holiday created")
    CHECKS.eq(resp.json["note"], "", "T18 holiday default note is empty")

    for label, body in [
        ("impossible date", {"holiday_date": "2027-02-30"}),
        ("wrong format", {"holiday_date": "26-01-2027"}),
        ("not a date", {"holiday_date": "soon"}),
        ("missing date", {"note": "x"}),
        ("long note", {"holiday_date": "2027-03-05", "note": "n" * 201}),
        ("unknown field", {"holiday_date": "2027-03-05", "note": "x", "extra": 1}),
    ]:
        resp = http("POST", f"{t18_base_a}/holidays", body, token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T18 holiday {label}")

    resp = http("GET", f"{t18_base_a}/holidays", token=op_token)
    CHECKS.eq(resp.status, 200, "T18 member reads holidays")
    CHECKS.eq(
        [h["holiday_date"] for h in resp.json["holidays"]],
        ["2027-01-26", "2027-10-02"],
        "T18 holidays listed in date order",
    )
    resp = http("GET", f"{t18_base_a}/holidays", token=out_token)
    assert_error(resp, 403, "forbidden", "T18 non-member holidays denied")
    resp = http("POST", f"{t18_base_a}/holidays", {"holiday_date": "2027-03-05"}, token=op_token)
    assert_error(resp, 403, "forbidden", "T18 non-admin holiday denied")
    resp = http("DELETE", f"{t18_base_a}/holidays/2027-01-26", token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 holiday deleted")
    CHECKS.eq(resp.json, {"removed": True}, "T18 holiday delete body")
    resp = http("DELETE", f"{t18_base_a}/holidays/2027-01-26", token=admin_token)
    assert_error(resp, 404, "not_found", "T18 second holiday delete is 404")
    resp = http("DELETE", f"{t18_base_a}/holidays/not-a-date", token=admin_token)
    assert_error(resp, 400, "invalid_request", "T18 holiday delete bad date")
    resp = http("GET", f"{t18_base_b}/holidays", token=admin_token)
    CHECKS.eq(resp.json, {"holidays": []}, "T18 factory B holidays isolated")

    # Direct SQL duplicates prove the unique indexes back the API's 409s.
    proc = psql_expect_error(
        "INSERT INTO notification_recipients "
        "(recipient_id, tenant_id, factory_id, purpose, channel, destination, "
        " display_name, is_active, created_at, updated_at) VALUES ("
        f"gen_random_uuid(), '{tenant_t18}', '{factory_t18}', 'ticket.new', 'whatsapp', "
        f"'{dest_new_1}', '', true, now(), now())"
    )
    CHECKS.ok(proc.returncode != 0, "T18 recipient unique index rejects direct duplicate")
    CHECKS.ok(
        "duplicate key" in (proc.stdout + proc.stderr),
        "T18 recipient duplicate is a unique violation",
    )
    proc = psql_expect_error(
        "INSERT INTO escalation_settings "
        "(tenant_id, factory_id, threshold_minutes, enabled, created_at, updated_at) VALUES ("
        f"'{tenant_t18}', '{factory_t18}', 30, true, now(), now())"
    )
    CHECKS.ok(proc.returncode != 0, "T18 escalation settings PK rejects direct duplicate")

    # Recipient resolution at enqueue time: one outbox row per configured
    # ticket.new recipient; replays stay deduplicated.
    resp = http(
        "POST",
        f"{t18_base_a}/assets",
        asset_payload(f"Asset T18 A1 {rid}", f"qr-t18-a1-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T18 asset A1 created")
    t18_asset_a1 = resp.json["id"]
    resp = http(
        "POST",
        f"{t18_base_b}/assets",
        asset_payload(f"Asset T18 B1 {rid}", f"qr-t18-b1-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T18 asset B1 created")
    t18_asset_b1 = resp.json["id"]

    t18_create = ticket_payload(
        f"{prefix}-t18-new", t18_asset_a1, "operator_reporter", ts(7410), op_id
    )
    resp = http("POST", f"{t18_base_a}/tickets", t18_create, token=op_token)
    CHECKS.eq(resp.status, 201, "T18 ticket created in configured factory")
    ticket_t18 = resp.json["ticket"]["id"]
    resp = http("POST", f"{t18_base_a}/tickets", t18_create, token=op_token)
    CHECKS.eq(resp.status, 200, "T18 ticket create replay status")
    CHECKS.ok(resp.json.get("replayed") is True, "T18 ticket create replayed")

    resp = http("GET", f"{t18_base_a}/notifications?ticket_id={ticket_t18}", token=admin_token)
    CHECKS.eq(resp.status, 200, "T18 notifications for ticket status")
    rows = resp.json["notifications"]
    CHECKS.eq(len(rows), 2, "T18 one row per configured recipient")
    CHECKS.eq(
        sorted((r["purpose"], r["recipient"]) for r in rows),
        [("ticket.new", dest_new_1), ("ticket.new", dest_new_2)],
        "T18 recipients resolved into outbox rows",
    )
    CHECKS.ok(all(r["state"] == "pending" for r in rows), "T18 resolved rows pending")
    CHECKS.ok(all(r["attempt_count"] == 0 for r in rows), "T18 resolved rows unattempted")

    # Still Down enqueues ticket.reopened rows for that purpose's recipients.
    resp = post_transition(
        tenant_t18,
        factory_t18,
        ticket_t18,
        trans_payload(
            f"{prefix}-t18-ack",
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            ts(7420),
            sup_id,
        ),
    )
    CHECKS.eq(resp.status, 200, "T18 ticket acknowledged")
    resp = post_transition(
        tenant_t18,
        factory_t18,
        ticket_t18,
        trans_payload(
            f"{prefix}-t18-res",
            "ticket.resolved",
            "supervisor_technician",
            "Acknowledged",
            1,
            ts(7430),
            sup_id,
        ),
    )
    CHECKS.eq(resp.status, 200, "T18 ticket resolved")
    resp = post_transition(
        tenant_t18,
        factory_t18,
        ticket_t18,
        trans_payload(
            f"{prefix}-t18-still",
            "ticket.still_down",
            "operator_reporter",
            "Resolved",
            1,
            ts(7440),
            op_id,
        ),
    )
    CHECKS.eq(resp.status, 200, "T18 ticket still down")
    resp = http("GET", f"{t18_base_a}/notifications?ticket_id={ticket_t18}", token=admin_token)
    rows = resp.json["notifications"]
    CHECKS.eq(len(rows), 3, "T18 still down adds one reopened row")
    reopened_rows = [r for r in rows if r["purpose"] == "ticket.reopened"]
    CHECKS.eq(len(reopened_rows), 1, "T18 single reopened row")
    CHECKS.eq(reopened_rows[0]["recipient"], dest_reopened_1, "T18 reopened recipient resolved")
    CHECKS.eq(reopened_rows[0]["cycle_no"], 2, "T18 reopened row is cycle 2")

    # An unconfigured factory keeps the single empty-recipient row.
    resp = http(
        "POST",
        f"{t18_base_b}/tickets",
        ticket_payload(f"{prefix}-t18-b", t18_asset_b1, "operator_reporter", ts(7450), op_b_id),
        token=op_b_token,
    )
    CHECKS.eq(resp.status, 201, "T18 ticket created in unconfigured factory")
    ticket_t18_b = resp.json["ticket"]["id"]
    resp = http("GET", f"{t18_base_b}/notifications?ticket_id={ticket_t18_b}", token=admin_token)
    rows = resp.json["notifications"]
    CHECKS.eq(len(rows), 1, "T18 unconfigured factory has one row")
    CHECKS.eq(rows[0]["purpose"], "ticket.new", "T18 unconfigured row purpose")
    CHECKS.ok(rows[0]["recipient"] is None, "T18 unconfigured row recipient is null")

    # ------------------------------------------------------------------ 19
    section("19. Notification dispatch claim and outcome")

    admin_token = bootstrap_admin()
    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant T19 {rid}"), token=admin_token)
    CHECKS.eq(resp.status, 201, "T19 tenant created")
    tenant_t19 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t19}/factories",
        factory_payload(f"Factory T19 A {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T19 factory A created")
    factory_t19 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t19}/factories",
        factory_payload(f"Factory T19 B {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T19 factory B created (unconfigured)")
    factory_t19_b = resp.json["id"]

    t19_base_a = f"/v1/tenants/{tenant_t19}/factories/{factory_t19}"
    t19_base_b = f"/v1/tenants/{tenant_t19}/factories/{factory_t19_b}"
    t19_claim_a = f"{t19_base_a}/notifications/claim"
    t19_claim_b = f"{t19_base_b}/notifications/claim"

    op_id = f"{prefix}-t19-op"
    sup_id = f"{prefix}-t19-sup"
    op_b_id = f"{prefix}-t19-opb"
    op_token = ensure_actor_token(op_id)
    ensure_membership(tenant_t19, factory_t19, op_id, "operator_reporter")
    sup_token = ensure_actor_token(sup_id)
    ensure_membership(tenant_t19, factory_t19, sup_id, "supervisor_technician")
    op_b_token = ensure_actor_token(op_b_id)
    ensure_membership(tenant_t19, factory_t19_b, op_b_id, "operator_reporter")

    # Two ticket.new recipients and one ticket.reopened recipient in A.
    t19_tag = uuid.uuid4().hex[:8]
    dest_1 = f"+9192{t19_tag}1"
    dest_2 = f"+9192{t19_tag}2"
    dest_5 = f"+9192{t19_tag}5"
    for label, purpose, dest in [
        ("new-1", "ticket.new", dest_1),
        ("new-2", "ticket.new", dest_2),
        ("reopened-1", "ticket.reopened", dest_5),
    ]:
        resp = http(
            "POST",
            f"{t19_base_a}/notifications/recipients",
            {"purpose": purpose, "destination": dest, "display_name": f"T19 {label}"},
            token=admin_token,
        )
        CHECKS.eq(resp.status, 201, f"T19 recipient {label} created")

    for label, asset_qr in [("a1", f"qr-t19-a1-{rid}"), ("a2", f"qr-t19-a2-{rid}"), ("a3", f"qr-t19-a3-{rid}")]:
        resp = http(
            "POST",
            f"{t19_base_a}/assets",
            asset_payload(f"Asset T19 {label} {rid}", asset_qr),
            token=admin_token,
        )
        CHECKS.eq(resp.status, 201, f"T19 asset {label} created")
        if label == "a1":
            t19_asset_1 = resp.json["id"]
        elif label == "a2":
            t19_asset_2 = resp.json["id"]
        else:
            t19_asset_3 = resp.json["id"]
    resp = http(
        "POST",
        f"{t19_base_b}/assets",
        asset_payload(f"Asset T19 b1 {rid}", f"qr-t19-b1-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T19 asset b1 created")
    t19_asset_b1 = resp.json["id"]

    tickets_t19 = f"{t19_base_a}/tickets"

    # Ticket X: two ticket.new rows (dest_1, dest_2).
    resp = http(
        "POST",
        tickets_t19,
        ticket_payload(f"{prefix}-t19-x", t19_asset_1, "operator_reporter", ts(7460), op_id),
        token=op_token,
    )
    CHECKS.eq(resp.status, 201, "T19 ticket X created")
    ticket_x = resp.json["ticket"]["id"]
    # Ticket Y: two ticket.new rows, then Still Down adds one ticket.reopened row.
    resp = http(
        "POST",
        tickets_t19,
        ticket_payload(f"{prefix}-t19-y", t19_asset_2, "operator_reporter", ts(7465), op_id),
        token=op_token,
    )
    CHECKS.eq(resp.status, 201, "T19 ticket Y created")
    ticket_y = resp.json["ticket"]["id"]
    resp = post_transition(
        tenant_t19,
        factory_t19,
        ticket_y,
        trans_payload(f"{prefix}-t19-y-ack", "ticket.acknowledged", "supervisor_technician", "New", 1, ts(7470), sup_id),
    )
    CHECKS.eq(resp.status, 200, "T19 ticket Y acknowledged")
    resp = post_transition(
        tenant_t19,
        factory_t19,
        ticket_y,
        trans_payload(f"{prefix}-t19-y-res", "ticket.resolved", "supervisor_technician", "Acknowledged", 1, ts(7475), sup_id),
    )
    CHECKS.eq(resp.status, 200, "T19 ticket Y resolved")
    resp = post_transition(
        tenant_t19,
        factory_t19,
        ticket_y,
        trans_payload(f"{prefix}-t19-y-still", "ticket.still_down", "operator_reporter", "Resolved", 1, ts(7480), op_id),
    )
    CHECKS.eq(resp.status, 200, "T19 ticket Y still down")
    # Ticket Z in the unconfigured factory: one empty-recipient row.
    resp = http(
        "POST",
        f"{t19_base_b}/tickets",
        ticket_payload(f"{prefix}-t19-z", t19_asset_b1, "operator_reporter", ts(7490), op_b_id),
        token=op_b_token,
    )
    CHECKS.eq(resp.status, 201, "T19 ticket Z created")
    ticket_z = resp.json["ticket"]["id"]

    # Authorization, scoping, and strict validation of the claim endpoint.
    resp = http("POST", t19_claim_a, {}, token=op_token)
    assert_error(resp, 403, "forbidden", "T19 non-admin claim denied")
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t19}/factories/{uuid.uuid4()}/notifications/claim",
        {"limit": 5},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T19 claim unknown factory")
    for label, body in [
        ("limit zero", {"limit": 0}),
        ("limit over max", {"limit": 101}),
        ("lease zero", {"lease_seconds": 0}),
        ("lease over max", {"lease_seconds": 601}),
        ("unknown field", {"limit": 5, "extra": 1}),
    ]:
        resp = http("POST", t19_claim_a, body, token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T19 claim {label}")
    resp = http("POST", t19_claim_a, token=admin_token)
    assert_error(resp, 400, "invalid_request", "T19 claim missing body")

    # Unaddressed rows are never claimable.
    resp = http("POST", t19_claim_b, {"limit": 10}, token=admin_token)
    CHECKS.eq(resp.status, 200, "T19 claim on unconfigured factory status")
    CHECKS.eq(resp.json["claimed"], [], "T19 unconfigured factory claims nothing")
    CHECKS.eq(resp.json["count"], 0, "T19 unconfigured factory claim count")

    # First claim leases the oldest row only.
    resp = http("POST", t19_claim_a, {"limit": 1, "lease_seconds": 60}, token=admin_token)
    CHECKS.eq(resp.status, 200, "T19 first claim status")
    CHECKS.eq(resp.json["count"], 1, "T19 first claim count")
    first_claim = resp.json["claimed"][0]
    CHECKS.eq(
        sorted(first_claim.keys()),
        sorted(
            [
                "outbox_id",
                "event_id",
                "purpose",
                "tenant_id",
                "factory_id",
                "ticket_id",
                "asset_id",
                "cycle_no",
                "recipient",
                "state",
                "attempt_count",
                "next_attempt_at",
                "last_error",
                "created_at",
                "updated_at",
            ]
        ),
        "T19 claimed row field set",
    )
    CHECKS.eq(first_claim["event_id"], f"{prefix}-t19-x", "T19 first claim is ticket X's event")
    CHECKS.eq(first_claim["ticket_id"], ticket_x, "T19 first claim ticket reference")
    CHECKS.eq(first_claim["asset_id"], t19_asset_1, "T19 first claim joined asset")
    # X's two rows share the enqueue timestamp, so which of the two
    # recipients is leased first follows the outbox_id tie-break.
    CHECKS.ok(
        first_claim["recipient"] in (dest_1, dest_2),
        "T19 first claim recipient is a configured ticket.new recipient",
    )
    CHECKS.eq(first_claim["purpose"], "ticket.new", "T19 first claim purpose")
    CHECKS.eq(first_claim["state"], "claimed", "T19 first claim state")
    CHECKS.eq(first_claim["attempt_count"], 1, "T19 first claim attempt count")
    CHECKS.eq(first_claim["cycle_no"], 1, "T19 first claim cycle")
    lease_until = datetime.fromisoformat(first_claim["next_attempt_at"].replace("Z", "+00:00"))
    claimed_at = datetime.fromisoformat(first_claim["updated_at"].replace("Z", "+00:00"))
    CHECKS.eq(int((lease_until - claimed_at).total_seconds()), 60, "T19 lease deadline is 60s out")
    x_first_outbox = first_claim["outbox_id"]

    # Second claim picks up the remaining rows; leased rows are excluded.
    resp = http("POST", t19_claim_a, {"limit": 10, "lease_seconds": 60}, token=admin_token)
    CHECKS.eq(resp.status, 200, "T19 second claim status")
    CHECKS.eq(resp.json["count"], 4, "T19 second claim count")
    second_ids = {row["outbox_id"] for row in resp.json["claimed"]}
    CHECKS.ok(x_first_outbox not in second_ids, "T19 leased row is not re-claimed")
    x_second = [row for row in resp.json["claimed"] if row["ticket_id"] == ticket_x]
    CHECKS.eq(len(x_second), 1, "T19 second claim has ticket X's other row")
    CHECKS.eq(x_second[0]["purpose"], "ticket.new", "T19 ticket X second row purpose")
    CHECKS.ok(
        x_second[0]["recipient"] in (dest_1, dest_2),
        "T19 ticket X second row recipient",
    )
    y_claimed = [row for row in resp.json["claimed"] if row["ticket_id"] == ticket_y]
    CHECKS.eq(
        sorted((row["purpose"], row["recipient"]) for row in y_claimed),
        [("ticket.new", dest_1), ("ticket.new", dest_2), ("ticket.reopened", dest_5)],
        "T19 second claim Y contents",
    )
    y_d1_outbox = [
        row for row in y_claimed if row["purpose"] == "ticket.new" and row["recipient"] == dest_1
    ][0]["outbox_id"]
    y_d2_outbox = [
        row for row in y_claimed if row["purpose"] == "ticket.new" and row["recipient"] == dest_2
    ][0]["outbox_id"]
    y_d5_outbox = [row for row in y_claimed if row["purpose"] == "ticket.reopened"][0]["outbox_id"]
    CHECKS.eq(
        [row for row in y_claimed if row["purpose"] == "ticket.reopened"][0]["cycle_no"],
        2,
        "T19 reopened claim is cycle 2",
    )

    # Nothing left to claim while leases are active.
    resp = http("POST", t19_claim_a, {"limit": 10}, token=admin_token)
    CHECKS.eq(resp.json["count"], 0, "T19 claim is empty while leases hold")

    # Ticket W: two fresh pending rows for the lease-takeover path.
    resp = http(
        "POST",
        tickets_t19,
        ticket_payload(f"{prefix}-t19-w", t19_asset_1, "operator_reporter", ts(7485), op_id),
        token=op_token,
    )
    CHECKS.eq(resp.status, 201, "T19 ticket W created")
    ticket_w = resp.json["ticket"]["id"]

    # Lease takeover: a 1s lease expires and the row is reclaimed.
    resp = http("POST", t19_claim_a, {"limit": 1, "lease_seconds": 1}, token=admin_token)
    CHECKS.eq(resp.json["count"], 1, "T19 short-lease claim count")
    w_d1_outbox = resp.json["claimed"][0]["outbox_id"]
    CHECKS.eq(resp.json["claimed"][0]["event_id"], f"{prefix}-t19-w", "T19 short-lease claim is ticket W")
    time.sleep(2.0)
    resp = http("POST", t19_claim_a, {"limit": 10, "lease_seconds": 60}, token=admin_token)
    CHECKS.eq(resp.json["count"], 2, "T19 takeover claim count")
    takeover = {row["outbox_id"]: row for row in resp.json["claimed"]}
    CHECKS.ok(w_d1_outbox in takeover, "T19 expired lease is taken over")
    CHECKS.eq(takeover[w_d1_outbox]["attempt_count"], 2, "T19 takeover increments attempts")

    # Outcome authorization, scoping, and validation.
    t19_outcome_a = f"{t19_base_a}/notifications"
    resp = http("POST", f"{t19_outcome_a}/{y_d1_outbox}/outcome", {"result": "sent"}, token=op_token)
    assert_error(resp, 403, "forbidden", "T19 non-admin outcome denied")
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t19}/factories/{uuid.uuid4()}/notifications/{y_d1_outbox}/outcome",
        {"result": "sent"},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T19 outcome unknown factory")
    resp = http(
        "POST", f"{t19_outcome_a}/{uuid.uuid4()}/outcome", {"result": "sent"}, token=admin_token
    )
    assert_error(resp, 404, "not_found", "T19 outcome unknown outbox row")
    for label, body in [
        ("bad result", {"result": "queued"}),
        ("error with sent", {"result": "sent", "error": "x"}),
        ("long error", {"result": "retry", "error": "e" * 501}),
        ("control character error", {"result": "retry", "error": "bad\nerror"}),
        ("unknown field", {"result": "sent", "extra": 1}),
    ]:
        resp = http(
            "POST", f"{t19_outcome_a}/{y_d1_outbox}/outcome", body, token=admin_token
        )
        assert_error(resp, 400, "invalid_request", f"T19 outcome {label}")

    # A fresh ticket V gives pending rows for the outcome tests.
    resp = http(
        "POST",
        tickets_t19,
        ticket_payload(f"{prefix}-t19-v", t19_asset_3, "operator_reporter", ts(7495), op_id),
        token=op_token,
    )
    CHECKS.eq(resp.status, 201, "T19 ticket V created")
    ticket_v = resp.json["ticket"]["id"]
    resp = http("GET", f"{t19_base_a}/notifications?ticket_id={ticket_v}", token=admin_token)
    v_rows = resp.json["notifications"]
    CHECKS.eq(len(v_rows), 2, "T19 ticket V has two rows")
    v_d1_outbox = [r for r in v_rows if r["recipient"] == dest_1][0]["outbox_id"]
    v_d2_outbox = [r for r in v_rows if r["recipient"] == dest_2][0]["outbox_id"]

    # Outcome on a row that was never claimed is a conflict.
    resp = http("POST", f"{t19_outcome_a}/{v_d1_outbox}/outcome", {"result": "sent"}, token=admin_token)
    assert_error(resp, 409, "dispatch_conflict", "T19 outcome on unclaimed row rejected")

    # sent closes the row and clears retry bookkeeping.
    resp = http("POST", f"{t19_outcome_a}/{y_d1_outbox}/outcome", {"result": "sent"}, token=admin_token)
    CHECKS.eq(resp.status, 200, "T19 sent outcome status")
    CHECKS.eq(resp.json["state"], "sent", "T19 sent outcome state")
    CHECKS.ok(resp.json["next_attempt_at"] is None, "T19 sent outcome clears next attempt")
    CHECKS.ok(resp.json["last_error"] is None, "T19 sent outcome clears error")
    CHECKS.eq(resp.json["attempt_count"], 1, "T19 sent outcome keeps attempt count")
    resp = http("POST", f"{t19_outcome_a}/{y_d1_outbox}/outcome", {"result": "sent"}, token=admin_token)
    assert_error(resp, 409, "dispatch_conflict", "T19 second sent outcome rejected")

    # retry schedules the fixed backoff and stores the sanitized error.
    resp = http(
        "POST",
        f"{t19_outcome_a}/{y_d2_outbox}/outcome",
        {"result": "retry", "error": "provider timeout"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T19 retry outcome status")
    CHECKS.eq(resp.json["state"], "retry_scheduled", "T19 retry outcome state")
    CHECKS.eq(resp.json["last_error"], "provider timeout", "T19 retry outcome stores error")
    retry_until = datetime.fromisoformat(resp.json["next_attempt_at"].replace("Z", "+00:00"))
    retried_at = datetime.fromisoformat(resp.json["updated_at"].replace("Z", "+00:00"))
    CHECKS.eq(int((retry_until - retried_at).total_seconds()), 60, "T19 retry backoff is 60s")
    # A retry-scheduled row is not claimable until the backoff passes.
    resp = http("POST", t19_claim_a, {"limit": 10}, token=admin_token)
    claim_ids = {row["outbox_id"] for row in resp.json["claimed"]}
    CHECKS.ok(y_d2_outbox not in claim_ids, "T19 retry row is not claimable during backoff")

    # retry without an error keeps last_error null.
    resp = http("POST", f"{t19_outcome_a}/{y_d5_outbox}/outcome", {"result": "retry"}, token=admin_token)
    CHECKS.eq(resp.status, 200, "T19 retry without error status")
    CHECKS.eq(resp.json["state"], "retry_scheduled", "T19 retry without error state")
    CHECKS.ok(resp.json["last_error"] is None, "T19 retry without error keeps null error")

    # failed_permanent closes the row with the error (v_d2 was claimed by
    # the backoff-check claim above).
    resp = http(
        "POST",
        f"{t19_outcome_a}/{v_d2_outbox}/outcome",
        {"result": "failed_permanent", "error": "invalid number"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T19 permanent outcome status")
    CHECKS.eq(resp.json["state"], "failed_permanent", "T19 permanent outcome state")
    CHECKS.eq(resp.json["last_error"], "invalid number", "T19 permanent outcome stores error")
    CHECKS.ok(resp.json["next_attempt_at"] is None, "T19 permanent outcome clears next attempt")

    # An exhausted retry budget fails permanently in the same statement.
    # Ticket W's first row is claimed with attempt_count 2; arrange the
    # budget boundary directly in PostgreSQL and confirm the policy.
    marker = psql(
        "UPDATE notification_outbox SET attempt_count = 5, next_attempt_at = NULL "
        f"WHERE outbox_id = '{w_d1_outbox}'"
    )
    CHECKS.ok("UPDATE 1" in marker, "T19 exhaustion fixture applied")
    resp = http(
        "POST",
        f"{t19_outcome_a}/{w_d1_outbox}/outcome",
        {"result": "retry", "error": "still failing"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T19 exhausted retry outcome status")
    CHECKS.eq(resp.json["state"], "failed_permanent", "T19 exhausted retry fails permanently")
    CHECKS.eq(resp.json["attempt_count"], 5, "T19 exhausted retry keeps attempt count")
    CHECKS.eq(resp.json["last_error"], "still failing", "T19 exhausted retry stores error")
    CHECKS.ok(resp.json["next_attempt_at"] is None, "T19 exhausted retry clears next attempt")

    # Closed and retrying rows stay out of claims; the visibility read
    # reflects every dispatch state.
    resp = http("POST", t19_claim_a, {"limit": 100}, token=admin_token)
    final_claim_ids = {row["outbox_id"] for row in resp.json["claimed"]}
    for outbox_id, label in [
        (y_d1_outbox, "sent"),
        (y_d2_outbox, "retry backoff"),
        (y_d5_outbox, "retry backoff"),
        (v_d2_outbox, "failed permanent"),
        (w_d1_outbox, "failed permanent"),
    ]:
        CHECKS.ok(outbox_id not in final_claim_ids, f"T19 {label} row is not claimable")

    resp = http("GET", f"{t19_base_a}/notifications?state=sent", token=admin_token)
    CHECKS.eq(len(resp.json["notifications"]), 1, "T19 one sent row visible")
    CHECKS.eq(resp.json["notifications"][0]["outbox_id"], y_d1_outbox, "T19 sent row identity")
    resp = http(
        "GET", f"{t19_base_a}/notifications?state=failed_permanent", token=admin_token
    )
    CHECKS.eq(
        sorted(row["outbox_id"] for row in resp.json["notifications"]),
        sorted([v_d2_outbox, w_d1_outbox]),
        "T19 failed-permanent rows visible",
    )
    resp = http(
        "GET", f"{t19_base_a}/notifications?state=retry_scheduled", token=admin_token
    )
    CHECKS.eq(
        sorted(row["outbox_id"] for row in resp.json["notifications"]),
        sorted([y_d2_outbox, y_d5_outbox]),
        "T19 retry-scheduled rows visible",
    )


    # ------------------------------------------------------------------ 20
    section("20. Escalation scheduler")

    admin_token = bootstrap_admin()
    now20 = datetime.now(timezone.utc).replace(microsecond=0)
    # Pick a fixed-offset timezone whose local wall clock is around midday so
    # business-hours math is far from midnight boundaries. Etc/GMT signs are
    # inverted (Etc/GMT-5 is UTC+5).
    tz_offset = 12 - now20.hour
    if tz_offset == 0:
        tz_name = "UTC"
    elif tz_offset > 0:
        tz_name = f"Etc/GMT-{tz_offset}"
    else:
        tz_name = f"Etc/GMT+{abs(tz_offset)}"
    local_now = now20 + timedelta(hours=tz_offset)
    local_minute = local_now.hour * 60 + local_now.minute
    local_dow = local_now.isoweekday()
    local_date_text = local_now.date().strftime("%Y-%m-%d")
    full_hours = [
        {"day_of_week": day, "start_minute": 0, "end_minute": 1440}
        for day in range(1, 8)
    ]
    op_t20 = f"{prefix}-t20-op"
    sup_t20 = f"{prefix}-t20-sup"
    tag20 = uuid.uuid4().hex[:8]

    def t20_new(label: str):
        resp = http(
            "POST",
            "/v1/tenants",
            tenant_payload(f"Tenant T20 {label} {rid}"),
            token=admin_token,
        )
        CHECKS.eq(resp.status, 201, f"T20 {label} tenant created")
        tenant = resp.json["id"]
        resp = http(
            "POST",
            f"/v1/tenants/{tenant}/factories",
            factory_payload(f"Factory T20 {label} {rid}", timezone=tz_name),
            token=admin_token,
        )
        CHECKS.eq(resp.status, 201, f"T20 {label} factory created")
        CHECKS.eq(resp.json["timezone"], tz_name, f"T20 {label} factory timezone echo")
        factory = resp.json["id"]
        base = f"/v1/tenants/{tenant}/factories/{factory}"
        resp = http(
            "POST",
            f"{base}/assets",
            asset_payload(f"Asset T20 {label} {rid}", f"qr-t20-{label}-{rid}"),
            token=admin_token,
        )
        CHECKS.eq(resp.status, 201, f"T20 {label} asset created")
        return tenant, factory, base, resp.json["id"]

    def t20_ticket(label: str, base: str, asset_id: str, opened_at: datetime):
        event_id = f"{prefix}-t20-{label}"
        resp = http(
            "POST",
            f"{base}/tickets",
            ticket_payload(
                event_id,
                asset_id,
                "operator_reporter",
                utc_stamp(opened_at),
                op_t20,
            ),
        )
        CHECKS.eq(resp.status, 201, f"T20 {label} ticket created")
        return resp.json["ticket"]["id"], event_id

    def t20_recipient(base: str, dest: str):
        resp = http(
            "POST",
            f"{base}/notifications/recipients",
            {"purpose": "escalation", "destination": dest, "display_name": f"T20 {dest}"},
            token=admin_token,
        )
        CHECKS.eq(resp.status, 201, f"T20 escalation recipient {dest} created")

    def t20_settings(base: str, threshold: int, enabled: bool = True):
        resp = http(
            "PUT",
            f"{base}/escalation-settings",
            {"threshold_minutes": threshold, "enabled": enabled},
            token=admin_token,
        )
        CHECKS.eq(
            resp.status,
            200,
            f"T20 settings threshold {threshold} enabled {enabled}",
        )

    def t20_hours(base: str, entries):
        resp = http(
            "PUT",
            f"{base}/business-hours",
            {"entries": entries},
            token=admin_token,
        )
        CHECKS.eq(resp.status, 200, "T20 business hours replaced")

    def t20_firings(ticket_id: str) -> int:
        return int(
            psql(
                "SELECT count(*) FROM escalation_firings "
                f"WHERE ticket_id = '{ticket_id}'"
            )
        )

    def t20_esc_rows(ticket_id: str) -> int:
        return int(
            psql(
                "SELECT count(*) FROM notification_outbox "
                f"WHERE ticket_id = '{ticket_id}' AND purpose = 'escalation'"
            )
        )

    def t20_wait(check, label: str, timeout: float = 20.0):
        deadline = time.time() + timeout
        last = None
        while time.time() < deadline:
            last = check()
            if last:
                return last
            time.sleep(0.25)
        raise AssertionError(f"T20 {label}: not met within {timeout}s (last={last!r})")

    # A: due escalation fans out to both configured escalation recipients,
    # is recorded once per cycle across repeated scheduler polls, and is
    # claimable through the dispatch interface with the firing event id.
    tenant_a, factory_a, base_a, asset_a = t20_new("A")
    esc_a1 = f"+9192{tag20}1"
    esc_a2 = f"+9192{tag20}2"
    t20_recipient(base_a, esc_a1)
    t20_recipient(base_a, esc_a2)
    t20_hours(base_a, full_hours)
    t20_settings(base_a, 1)
    ticket_a, create_event_a = t20_ticket(
        "a", base_a, asset_a, now20 - timedelta(seconds=180)
    )
    t20_wait(lambda: t20_firings(ticket_a) == 1, "A firing")
    firing_a = psql(
        "SELECT escalation_event_id FROM escalation_firings "
        f"WHERE ticket_id = '{ticket_a}' AND cycle_no = 1"
    )
    CHECKS.eq(len(firing_a), 36, "T20 A firing event id is a UUID")

    resp = http("GET", f"{base_a}/notifications?limit=100", token=admin_token)
    CHECKS.eq(resp.status, 200, "T20 A notifications status")
    esc_rows_a = [
        row for row in resp.json["notifications"] if row["purpose"] == "escalation"
    ]
    CHECKS.eq(
        sorted(row["recipient"] for row in esc_rows_a),
        sorted([esc_a1, esc_a2]),
        "T20 A one escalation row per recipients",
    )
    for row in esc_rows_a:
        CHECKS.eq(row["state"], "pending", "T20 A escalation starts pending")
        CHECKS.eq(row["cycle_no"], 1, "T20 A escalation cycle number")
        CHECKS.eq(row["ticket_id"], ticket_a, "T20 A escalation ticket id")
        CHECKS.eq(row["event_id"], firing_a, "T20 A escalation carries firing event id")
        CHECKS.eq(row["attempt_count"], 0, "T20 A escalation zero attempts")
        CHECKS.ok(row["next_attempt_at"] is None, "T20 A escalation no next attempt")
        CHECKS.ok(row["last_error"] is None, "T20 A escalation no error")

    time.sleep(1.5)
    CHECKS.eq(t20_firings(ticket_a), 1, "T20 A firing remains once across polls")
    CHECKS.eq(t20_esc_rows(ticket_a), 2, "T20 A escalation rows remain deduplicated")

    resp = http(
        "POST",
        f"{base_a}/notifications/claim",
        {"limit": 100, "lease_seconds": 60},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T20 A claim status")
    claimed_a = resp.json["claimed"]
    CHECKS.eq(len(claimed_a), 2, "T20 A claims both escalation rows")
    CHECKS.eq(
        sorted(row["recipient"] for row in claimed_a),
        sorted([esc_a1, esc_a2]),
        "T20 A claimed escalation recipients",
    )
    for row in claimed_a:
        CHECKS.eq(row["purpose"], "escalation", "T20 A claimed purpose")
        CHECKS.eq(row["event_id"], firing_a, "T20 A claimed firing event id")
        CHECKS.eq(row["asset_id"], asset_a, "T20 A claimed asset id")
        CHECKS.eq(row["state"], "claimed", "T20 A claimed state")
        CHECKS.eq(row["attempt_count"], 1, "T20 A claimed attempt count")
        outcome = http(
            "POST",
            f"{base_a}/notifications/{row['outbox_id']}/outcome",
            {"result": "sent"},
            token=admin_token,
        )
        CHECKS.eq(outcome.status, 200, "T20 A escalation outcome sent status")
        CHECKS.eq(outcome.json["state"], "sent", "T20 A escalation outcome sent state")

    # Database guarantees: one firing per ticket/cycle, and escalation rows
    # must reference a firing rather than a lifecycle ledger event.
    dup_fire = psql_expect_error(
        "INSERT INTO escalation_firings "
        "(escalation_event_id, tenant_id, factory_id, ticket_id, cycle_no, fired_at) "
        f"VALUES ('{uuid.uuid4()}', '{tenant_a}', '{factory_a}', '{ticket_a}', 1, now())"
    )
    CHECKS.ok(
        dup_fire.returncode != 0
        and "escalation_firings_ticket_id_cycle_no_key" in (dup_fire.stderr or ""),
        "T20 duplicate firing rejected",
    )
    bad_source = psql_expect_error(
        "INSERT INTO notification_outbox "
        "(outbox_id, event_id, escalation_event_id, purpose, tenant_id, factory_id, "
        " ticket_id, cycle_no, recipient, created_at, updated_at) VALUES ("
        f"'{uuid.uuid4()}', NULL, NULL, 'escalation', '{tenant_a}', '{factory_a}', "
        f"'{ticket_a}', 1, '+910000000000', now(), now())"
    )
    CHECKS.ok(
        bad_source.returncode != 0
        and "notification_outbox_source_check" in (bad_source.stderr or ""),
        "T20 escalation row requires a firing reference",
    )
    mixed_source = psql_expect_error(
        "INSERT INTO notification_outbox "
        "(outbox_id, event_id, escalation_event_id, purpose, tenant_id, factory_id, "
        " ticket_id, cycle_no, recipient, created_at, updated_at) VALUES ("
        f"'{uuid.uuid4()}', '{create_event_a}', '{firing_a}', 'escalation', "
        f"'{tenant_a}', '{factory_a}', '{ticket_a}', 1, '+910000000001', now(), now())"
    )
    CHECKS.ok(
        mixed_source.returncode != 0
        and "notification_outbox_source_check" in (mixed_source.stderr or ""),
        "T20 escalation row rejects a mixed source reference",
    )

    # B: no escalation recipient configured -> one empty-recipient row,
    # visible but never claimable.
    _, _, base_b, asset_b = t20_new("B")
    t20_hours(base_b, full_hours)
    t20_settings(base_b, 1)
    ticket_b, _ = t20_ticket("b", base_b, asset_b, now20 - timedelta(seconds=180))
    t20_wait(lambda: t20_firings(ticket_b) == 1, "B firing")
    firing_b = psql(
        "SELECT escalation_event_id FROM escalation_firings "
        f"WHERE ticket_id = '{ticket_b}'"
    )
    resp = http("GET", f"{base_b}/notifications?limit=100", token=admin_token)
    esc_rows_b = [
        row for row in resp.json["notifications"] if row["purpose"] == "escalation"
    ]
    CHECKS.eq(len(esc_rows_b), 1, "T20 B keeps one unaddressed escalation row")
    CHECKS.ok(esc_rows_b[0]["recipient"] is None, "T20 B recipient is null")
    CHECKS.eq(esc_rows_b[0]["state"], "pending", "T20 B unaddressed row pending")
    CHECKS.eq(esc_rows_b[0]["event_id"], firing_b, "T20 B unaddressed row carries firing id")
    resp = http(
        "POST",
        f"{base_b}/notifications/claim",
        {"limit": 100, "lease_seconds": 60},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T20 B claim status")
    CHECKS.eq(resp.json["claimed"], [], "T20 B unaddressed escalation never claimable")

    # C: disabled rule never fires.
    _, _, base_c, asset_c = t20_new("C")
    t20_recipient(base_c, f"+9192{tag20}3")
    t20_hours(base_c, full_hours)
    t20_settings(base_c, 1, enabled=False)
    ticket_c, _ = t20_ticket("c", base_c, asset_c, now20 - timedelta(seconds=180))
    time.sleep(1.5)
    CHECKS.eq(t20_firings(ticket_c), 0, "T20 C disabled rule does not fire")
    CHECKS.eq(t20_esc_rows(ticket_c), 0, "T20 C disabled rule enqueues nothing")

    # D: no business hours configured means the rule never fires; adding a
    # window covering now releases it.
    _, _, base_d, asset_d = t20_new("D")
    t20_recipient(base_d, f"+9192{tag20}4")
    t20_settings(base_d, 1)
    ticket_d, _ = t20_ticket("d", base_d, asset_d, now20 - timedelta(seconds=180))
    time.sleep(1.5)
    CHECKS.eq(t20_firings(ticket_d), 0, "T20 D no business hours never fires")
    t20_hours(base_d, full_hours)
    t20_wait(lambda: t20_firings(ticket_d) == 1, "D firing after hours configured")

    # E: a holiday on the factory-local current date suppresses evaluation
    # until the holiday is removed.
    _, _, base_e, asset_e = t20_new("E")
    t20_recipient(base_e, f"+9192{tag20}5")
    t20_hours(base_e, full_hours)
    t20_settings(base_e, 1)
    resp = http(
        "POST",
        f"{base_e}/holidays",
        {"holiday_date": local_date_text, "note": "T20 synthetic holiday"},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T20 E holiday created")
    ticket_e, _ = t20_ticket("e", base_e, asset_e, now20 - timedelta(seconds=180))
    time.sleep(1.5)
    CHECKS.eq(t20_firings(ticket_e), 0, "T20 E holiday suppresses escalation")
    resp = http("DELETE", f"{base_e}/holidays/{local_date_text}", token=admin_token)
    CHECKS.eq(resp.status, 200, "T20 E holiday deleted")
    t20_wait(lambda: t20_firings(ticket_e) == 1, "E firing after holiday removed")

    # F: threshold is enforced; lowering it below elapsed business time
    # releases the escalation.
    _, _, base_f, asset_f = t20_new("F")
    t20_recipient(base_f, f"+9192{tag20}6")
    t20_hours(base_f, full_hours)
    t20_settings(base_f, 2)
    ticket_f, _ = t20_ticket("f", base_f, asset_f, now20 - timedelta(seconds=90))
    time.sleep(1.5)
    CHECKS.eq(t20_firings(ticket_f), 0, "T20 F below threshold does not fire")
    t20_settings(base_f, 1)
    t20_wait(lambda: t20_firings(ticket_f) == 1, "F firing after threshold lowered")

    # G: "now" must be inside a business-hour window; a window covering
    # earlier local time does not fire, and a window covering now does.
    _, _, base_g, asset_g = t20_new("G")
    t20_recipient(base_g, f"+9192{tag20}7")
    t20_settings(base_g, 1)
    closed_hours = [
        {
            "day_of_week": day,
            "start_minute": local_minute - 180,
            "end_minute": local_minute - 120,
        }
        for day in range(1, 8)
    ]
    t20_hours(base_g, closed_hours)
    ticket_g, _ = t20_ticket("g", base_g, asset_g, now20 - timedelta(seconds=180))
    time.sleep(1.5)
    CHECKS.eq(t20_firings(ticket_g), 0, "T20 G outside business hours does not fire")
    open_hours = [
        {
            "day_of_week": day,
            "start_minute": local_minute - 30,
            "end_minute": local_minute + 30,
        }
        for day in range(1, 8)
    ]
    t20_hours(base_g, open_hours)
    t20_wait(lambda: t20_firings(ticket_g) == 1, "G firing inside business hours")

    # H: the threshold is measured in business minutes, not calendar time.
    # The ticket was opened 6 days ago, but only today's weekday has windows,
    # so the elapsed business time is just the minutes since local midnight.
    _, _, base_h, asset_h = t20_new("H")
    t20_recipient(base_h, f"+9192{tag20}8")
    t20_hours(
        base_h,
        [{"day_of_week": local_dow, "start_minute": 0, "end_minute": 1440}],
    )
    t20_settings(base_h, local_minute + 30)
    ticket_h, _ = t20_ticket("h", base_h, asset_h, now20 - timedelta(days=6))
    time.sleep(1.5)
    CHECKS.eq(
        t20_firings(ticket_h),
        0,
        "T20 H non-business days do not count toward threshold",
    )
    t20_settings(base_h, max(1, local_minute - 30))
    t20_wait(lambda: t20_firings(ticket_h) == 1, "H firing once business minutes reach threshold")

    # I: acknowledging a cycle suppresses a pending escalation and prevents
    # any later firing for that already-acknowledged cycle.
    tenant_i, factory_i, base_i, asset_i = t20_new("I")
    t20_recipient(base_i, f"+9192{tag20}9")
    t20_hours(base_i, full_hours)
    t20_settings(base_i, 1)
    ticket_i, _ = t20_ticket("i", base_i, asset_i, now20 - timedelta(seconds=180))
    t20_wait(lambda: t20_firings(ticket_i) == 1, "I firing before ack")
    ack_time = datetime.now(timezone.utc).replace(microsecond=0)
    resp = post_transition(
        tenant_i,
        factory_i,
        ticket_i,
        trans_payload(
            f"{prefix}-t20-i-ack",
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            utc_stamp(ack_time),
            sup_t20,
        ),
    )
    CHECKS.eq(resp.status, 200, "T20 I ticket acknowledged")
    resp = http("GET", f"{base_i}/notifications?state=blocked&limit=100", token=admin_token)
    CHECKS.eq(resp.status, 200, "T20 I blocked notifications status")
    blocked_i = [
        row for row in resp.json["notifications"] if row["purpose"] == "escalation"
    ]
    CHECKS.eq(len(blocked_i), 1, "T20 I pending escalation becomes blocked")
    CHECKS.eq(blocked_i[0]["state"], "blocked", "T20 I blocked state visible")
    CHECKS.eq(blocked_i[0]["ticket_id"], ticket_i, "T20 I blocked row ticket id")
    resp = http(
        "POST",
        f"{base_i}/notifications/claim",
        {"limit": 100, "lease_seconds": 60},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T20 I claim status")
    CHECKS.eq(resp.json["claimed"], [], "T20 I blocked escalation never claimable")
    time.sleep(1.5)
    CHECKS.eq(t20_firings(ticket_i), 1, "T20 I acknowledged cycle does not refire")
    resp = http("GET", f"{base_i}/notifications?limit=100", token=admin_token)
    esc_rows_i = [
        row for row in resp.json["notifications"] if row["purpose"] == "escalation"
    ]
    CHECKS.eq(len(esc_rows_i), 1, "T20 I only the suppressed escalation row exists")

    # J: a new cycle re-arms escalation exactly once; an older acknowledged
    # cycle never fires. Configure escalation only after cycle 2 opens so
    # only the current unacknowledged cycle is eligible.
    tenant_j, factory_j, base_j, asset_j = t20_new("J")
    t20_recipient(base_j, f"+9192{tag20}a")
    t20_hours(base_j, full_hours)
    ticket_j, _ = t20_ticket("j", base_j, asset_j, now20 - timedelta(seconds=300))
    resp = post_transition(
        tenant_j,
        factory_j,
        ticket_j,
        trans_payload(
            f"{prefix}-t20-j-ack",
            "ticket.acknowledged",
            "supervisor_technician",
            "New",
            1,
            utc_stamp(now20 - timedelta(seconds=290)),
            sup_t20,
        ),
    )
    CHECKS.eq(resp.status, 200, "T20 J cycle 1 acknowledged")
    resp = post_transition(
        tenant_j,
        factory_j,
        ticket_j,
        trans_payload(
            f"{prefix}-t20-j-res",
            "ticket.resolved",
            "supervisor_technician",
            "Acknowledged",
            1,
            utc_stamp(now20 - timedelta(seconds=280)),
            sup_t20,
        ),
    )
    CHECKS.eq(resp.status, 200, "T20 J cycle 1 resolved")
    resp = post_transition(
        tenant_j,
        factory_j,
        ticket_j,
        trans_payload(
            f"{prefix}-t20-j-still",
            "ticket.still_down",
            "operator_reporter",
            "Resolved",
            1,
            utc_stamp(now20 - timedelta(seconds=270)),
            op_t20,
        ),
    )
    CHECKS.eq(resp.status, 200, "T20 J cycle 2 opened")
    t20_settings(base_j, 1)
    t20_wait(lambda: t20_firings(ticket_j) == 1, "J cycle 2 firing")
    CHECKS.eq(
        psql(f"SELECT string_agg(cycle_no::text, ',') FROM escalation_firings WHERE ticket_id = '{ticket_j}'"),
        "2",
        "T20 J escalates only the new unacknowledged cycle",
    )
    resp = http("GET", f"{base_j}/notifications?limit=100", token=admin_token)
    esc_rows_j = [
        row for row in resp.json["notifications"] if row["purpose"] == "escalation"
    ]
    CHECKS.eq(len(esc_rows_j), 1, "T20 J one escalation row for cycle 2")
    CHECKS.eq(esc_rows_j[0]["cycle_no"], 2, "T20 J escalation row cycle number")
    CHECKS.eq(esc_rows_j[0]["recipient"], f"+9192{tag20}a", "T20 J escalation recipient")


    # ------------------------------------------------------------------ 21
    section("21. Engine-owned PM register and assembled owner-summary delivery")

    admin_token = bootstrap_admin()
    resp = http(
        "POST",
        "/v1/tenants",
        tenant_payload(f"Tenant T21 {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T21 tenant created")
    tenant_t21 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t21}/factories",
        factory_payload(f"Factory T21 A {rid}", timezone="UTC"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T21 factory created")
    factory_t21 = resp.json["id"]
    base21 = f"/v1/tenants/{tenant_t21}/factories/{factory_t21}"
    resp = http(
        "POST",
        f"{base21}/assets",
        asset_payload(f"Asset T21 A {rid}", f"qr-t21-a-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T21 asset A created")
    asset_t21 = resp.json["id"]
    resp = http(
        "POST",
        f"{base21}/assets",
        asset_payload(f"Asset T21 B {rid}", f"qr-t21-b-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T21 asset B created")
    asset_t21_b = resp.json["id"]

    today21 = datetime.now(timezone.utc).date()

    def d21(offset_days: int) -> str:
        return (today21 + timedelta(days=offset_days)).strftime("%Y-%m-%d")

    def t21_wait(check, label: str, timeout: float = 20.0):
        deadline = time.time() + timeout
        last = None
        while time.time() < deadline:
            last = check()
            if last:
                return last
            time.sleep(0.25)
        raise AssertionError(f"T21 {label}: not met within {timeout}s (last={last!r})")

    member_t21 = f"{prefix}-t21-member"
    member_token_21 = ensure_actor_token(member_t21)
    ensure_membership(tenant_t21, factory_t21, member_t21, "supervisor_technician")
    outsider_t21 = f"{prefix}-t21-out"
    outsider_token_21 = ensure_actor_token(outsider_t21)

    # --- PM register authorization and creation ---
    pm_path = f"{base21}/pm-items"
    resp = http("GET", pm_path, token=outsider_token_21)
    assert_error(resp, 403, "forbidden", "T21 non-member PM list denied")
    resp = http(
        "POST",
        pm_path,
        {"asset_id": asset_t21, "description": "x", "due_date": d21(0)},
        token=member_token_21,
    )
    assert_error(resp, 403, "forbidden", "T21 non-admin PM create denied")
    def t21_create(
        label: str,
        due_offset: int,
        asset_id: str = None,
        description: str = None,
        note: str = "",
        **extra,
    ) -> dict:
        payload = {
            "asset_id": asset_id or asset_t21,
            "description": description or f"PM {label} {rid}",
            "due_date": d21(due_offset),
            "note": note,
        }
        payload.update(extra)
        resp = http("POST", pm_path, payload, token=admin_token)
        CHECKS.eq(resp.status, 201, f"T21 PM {label} created")
        return resp.json

    # Validation failures before creating real rows.
    bad_pm_bodies = [
        ("missing description", {"asset_id": asset_t21, "due_date": d21(0)}),
        ("empty description", {"asset_id": asset_t21, "description": "   ", "due_date": d21(0)}),
        ("long description", {"asset_id": asset_t21, "description": "x" * 201, "due_date": d21(0)}),
        ("bad due date format", {"asset_id": asset_t21, "description": "x", "due_date": "2026-1-1"}),
        ("nonexistent due date", {"asset_id": asset_t21, "description": "x", "due_date": "2026-02-30"}),
        ("bad asset uuid", {"asset_id": "nope", "description": "x", "due_date": d21(0)}),
        ("long note", {"asset_id": asset_t21, "description": "x", "due_date": d21(0), "note": "n" * 501}),
        (
            "unknown field",
            {"asset_id": asset_t21, "description": "x", "due_date": d21(0), "extra": 1},
        ),
    ]
    for label, body in bad_pm_bodies:
        resp = http("POST", pm_path, body, token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T21 PM create {label}")
    resp = http(
        "POST",
        pm_path,
        {"asset_id": str(uuid.uuid4()), "description": "x", "due_date": d21(0)},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T21 PM create unknown asset")
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t21}/factories/{uuid.uuid4()}/pm-items",
        {"asset_id": asset_t21, "description": "x", "due_date": d21(0)},
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T21 PM create unknown factory")

    item_overdue1 = t21_create("overdue1", -3)
    item_overdue2 = t21_create("overdue2", -1)
    item_future = t21_create("future", 5)
    item_today = t21_create("today", 0)
    item_late = t21_create("late", -2, note="original note")
    item_ontime = t21_create("ontime", -4, asset_id=asset_t21_b)

    CHECKS.eq(item_overdue1["status"], "not_done", "T21 created item status not_done")
    CHECKS.eq(item_overdue1["completed_on"], None, "T21 created item completed_on null")
    CHECKS.eq(item_overdue1["completed_by"], None, "T21 created item completed_by null")
    CHECKS.eq(item_overdue1["due_date"], d21(-3), "T21 created item due_date echo")
    CHECKS.eq(item_overdue1["note"], "", "T21 created item default note empty")
    CHECKS.eq(item_late["note"], "original note", "T21 created item note stored")
    CHECKS.eq(item_overdue1["tenant_id"], tenant_t21, "T21 item tenant echo")
    CHECKS.eq(item_overdue1["factory_id"], factory_t21, "T21 item factory echo")
    CHECKS.eq(item_overdue1["asset_id"], asset_t21, "T21 item asset echo")

    # --- Listing, filters, paging, validation ---
    def t21_list(query: str = "", token=None):
        return http(
            "GET",
            f"{pm_path}{('?' + query) if query else ''}",
            token=token or admin_token,
        )

    resp = t21_list()
    CHECKS.eq(resp.status, 200, "T21 PM list status")
    CHECKS.eq(len(resp.json["items"]), 6, "T21 PM list returns six items")
    CHECKS.eq(resp.json["next_cursor"], None, "T21 PM list no cursor on full page")
    CHECKS.eq(set(resp.json.keys()), {"items", "next_cursor"}, "T21 PM list exact keys")

    resp = t21_list("status=overdue")
    CHECKS.eq(resp.status, 200, "T21 PM overdue list status")
    overdue_ids = {row["id"] for row in resp.json["items"]}
    CHECKS.eq(
        overdue_ids,
        {item_overdue1["id"], item_overdue2["id"], item_late["id"], item_ontime["id"]},
        "T21 PM overdue list contains only incomplete items due before today",
    )
    resp = t21_list("status=done")
    CHECKS.eq(resp.status, 200, "T21 PM done list status")
    CHECKS.eq(resp.json["items"], [], "T21 PM done list empty before completion")
    resp = t21_list("status=not_done")
    CHECKS.eq(len(resp.json["items"]), 6, "T21 PM not_done list contains all items")
    resp = t21_list(f"asset_id={asset_t21_b}")
    CHECKS.eq(
        [row["id"] for row in resp.json["items"]],
        [item_ontime["id"]],
        "T21 PM asset filter",
    )

    # Keyset paging over created_at,id.
    seen_ids = []
    cursor = None
    for _ in range(4):
        query = "limit=2" + (f"&cursor={cursor}" if cursor else "")
        resp = t21_list(query)
        CHECKS.eq(resp.status, 200, "T21 PM paged list status")
        seen_ids.extend(row["id"] for row in resp.json["items"])
        cursor = resp.json["next_cursor"]
        if cursor is None:
            break
    CHECKS.eq(len(seen_ids), 6, "T21 PM paging yields all items once")
    CHECKS.eq(len(set(seen_ids)), 6, "T21 PM paging yields no duplicates")
    CHECKS.eq(cursor, None, "T21 PM paging ends without cursor")

    for label, query in [
        ("bad status", "status=bogus"),
        ("limit zero", "limit=0"),
        ("limit over max", "limit=101"),
        ("limit non integer", "limit=abc"),
        ("bad cursor", "cursor=garbage"),
        ("bad asset uuid", "asset_id=nope"),
        ("unknown param", "foo=1"),
    ]:
        resp = t21_list(query)
        assert_error(resp, 400, "invalid_request", f"T21 PM list {label}")
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_t21}/factories/{uuid.uuid4()}/pm-items",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T21 PM list unknown factory")
    resp = t21_list(token=outsider_token_21)
    assert_error(resp, 403, "forbidden", "T21 PM list outsider denied after creation")
    resp = t21_list(token=member_token_21)
    CHECKS.eq(resp.status, 200, "T21 PM list member allowed")

    # --- Completion ---
    def t21_complete(item_id: str, completed_on: str, completed_by: str = "sup-t21", **extra):
        payload = {"completed_on": completed_on, "completed_by": completed_by}
        payload.update(extra)
        return http("POST", f"{pm_path}/{item_id}/complete", payload, token=admin_token)

    # Validation failures do not change state.
    for label, kwargs in [
        ("bad completed_on", {"completed_on": "2026-13-01"}),
        ("empty completed_by", {"completed_on": d21(0), "completed_by": "  "}),
        ("control char completed_by", {"completed_on": d21(0), "completed_by": "a\nb"}),
    ]:
        resp = t21_complete(item_today["id"], **kwargs)
        assert_error(resp, 400, "invalid_request", f"T21 complete {label}")
    resp = http(
        "POST",
        f"{pm_path}/{item_today['id']}/complete",
        {"completed_on": d21(0), "completed_by": "sup-t21", "extra": 1},
        token=admin_token,
    )
    assert_error(resp, 400, "invalid_request", "T21 complete unknown field")
    resp = t21_complete(item_today["id"], d21(0))
    CHECKS.eq(resp.status, 200, "T21 complete today item")
    CHECKS.eq(resp.json["status"], "done", "T21 completed today status done")
    CHECKS.eq(resp.json["completed_on"], d21(0), "T21 completed today on date echo")
    CHECKS.eq(resp.json["completed_by"], "sup-t21", "T21 completed today by echo")
    CHECKS.eq(resp.json["note"], "", "T21 complete without note keeps empty note")

    resp = t21_complete(item_late["id"], d21(-1), completed_by="sup-late", note="fixed late")
    CHECKS.eq(resp.status, 200, "T21 complete late item")
    CHECKS.eq(resp.json["completed_on"], d21(-1), "T21 late item completion date")
    CHECKS.eq(resp.json["note"], "fixed late", "T21 complete replaces note when supplied")
    CHECKS.eq(resp.json["completed_by"], "sup-late", "T21 late item completer")

    resp = t21_complete(item_ontime["id"], d21(-4))
    CHECKS.eq(resp.status, 200, "T21 complete on-time item")

    # Re-completing is a conflict and an outsider/unknown id is rejected.
    resp = t21_complete(item_today["id"], d21(0))
    assert_error(resp, 409, "pm_item_conflict", "T21 complete already-done item conflict")
    resp = t21_complete(str(uuid.uuid4()), d21(0))
    assert_error(resp, 404, "not_found", "T21 complete unknown item")
    resp = http(
        "POST",
        f"{pm_path}/{item_today['id']}/complete",
        {"completed_on": d21(0), "completed_by": "x"},
        token=member_token_21,
    )
    assert_error(resp, 403, "forbidden", "T21 non-admin complete denied")

    resp = t21_list("status=done")
    CHECKS.eq(
        {row["id"] for row in resp.json["items"]},
        {item_today["id"], item_late["id"], item_ontime["id"]},
        "T21 PM done list contains completed items",
    )
    resp = t21_list("status=overdue")
    CHECKS.eq(
        {row["id"] for row in resp.json["items"]},
        {item_overdue1["id"], item_overdue2["id"]},
        "T21 PM overdue list excludes completed items",
    )

    # --- Extended report summary metrics ---
    summary_path = f"{base21}/reports/summary"
    as_of_21 = utc_stamp(datetime.now(timezone.utc) + timedelta(seconds=30))
    resp = http(
        "GET",
        f"{summary_path}?lookback_days=10&as_of={urllib.parse.quote(as_of_21)}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T21 summary status")
    summary_21 = resp.json
    CHECKS.eq(
        summary_21["pm_overdue"],
        {"count": 2, "oldest_days_overdue": 3},
        "T21 summary pm_overdue",
    )
    CHECKS.eq(
        summary_21["pm_completion"]["due_count"],
        5,
        "T21 summary pm due count",
    )
    CHECKS.eq(
        summary_21["pm_completion"]["completed_count"],
        3,
        "T21 summary pm completed count",
    )
    CHECKS.eq(
        summary_21["pm_completion"]["on_time_completed_count"],
        2,
        "T21 summary pm on-time count",
    )
    CHECKS.ok(
        summary_21["pm_completion"]["completion_rate"] is not None
        and abs(summary_21["pm_completion"]["completion_rate"] - 0.6) < 1e-9,
        "T21 summary pm completion rate 3/5",
    )
    CHECKS.ok(
        summary_21["pm_completion"]["on_time_rate"] is not None
        and abs(summary_21["pm_completion"]["on_time_rate"] - (2 / 3)) < 1e-9,
        "T21 summary pm on-time rate 2/3",
    )
    CHECKS.eq(
        summary_21["delivery"],
        {
            "failed_permanent": 0,
            "retrying": 0,
            "blocked": 0,
            "unaddressed": 0,
            "recovered": 0,
        },
        "T21 summary delivery metrics for empty outbox",
    )
    CHECKS.eq(
        summary_21["escalations"],
        {"fired": 0, "failed_permanent": 0, "recovered": 0},
        "T21 summary escalation metrics for empty firings",
    )

    # Narrow lookback excludes older due items: only today and yesterday remain
    # (item_today due 0, item_late due -2 is outside a 2-day window? window
    # starts 2 days before as_of's local date, so -2 is included; -3/-4 are not).
    resp = http(
        "GET",
        f"{summary_path}?lookback_days=2&as_of={urllib.parse.quote(as_of_21)}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T21 summary short lookback status")
    CHECKS.eq(
        resp.json["pm_completion"]["due_count"],
        3,
        "T21 summary short lookback due count (today, -1, -2)",
    )
    CHECKS.eq(
        resp.json["pm_completion"]["completed_count"],
        2,
        "T21 summary short lookback completed count (today, -2)",
    )
    CHECKS.eq(
        resp.json["pm_completion"]["on_time_completed_count"],
        1,
        "T21 summary short lookback on-time count (today)",
    )

    # --- Owner-summary schedule and cadence worker ---
    schedule_path = f"{summary_path}/schedule"
    deliveries_path = f"{summary_path}/deliveries"

    resp = http("GET", schedule_path, token=admin_token)
    assert_error(resp, 404, "not_found", "T21 schedule absent before configuration")
    resp = http("GET", schedule_path, token=outsider_token_21)
    assert_error(resp, 403, "forbidden", "T21 schedule outsider denied")
    resp = http(
        "PUT",
        schedule_path,
        {"cadence_days": 1, "lookback_days": 10, "enabled": True},
        token=member_token_21,
    )
    assert_error(resp, 403, "forbidden", "T21 schedule non-admin write denied")

    for label, body in [
        ("cadence zero", {"cadence_days": 0, "lookback_days": 10, "enabled": True}),
        ("cadence over max", {"cadence_days": 91, "lookback_days": 10, "enabled": True}),
        ("lookback zero", {"cadence_days": 1, "lookback_days": 0, "enabled": True}),
        ("lookback over max", {"cadence_days": 1, "lookback_days": 3651, "enabled": True}),
        ("cadence float", {"cadence_days": 1.5, "lookback_days": 10, "enabled": True}),
        ("cadence string", {"cadence_days": "1", "lookback_days": 10, "enabled": True}),
        ("missing enabled", {"cadence_days": 1, "lookback_days": 10}),
        (
            "unknown field",
            {"cadence_days": 1, "lookback_days": 10, "enabled": True, "x": 1},
        ),
    ]:
        resp = http("PUT", schedule_path, body, token=admin_token)
        assert_error(resp, 400, "invalid_request", f"T21 schedule {label}")

    resp = http(
        "PUT",
        schedule_path,
        {"cadence_days": 1, "lookback_days": 10, "enabled": True},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T21 schedule upsert status")
    schedule_21 = resp.json
    CHECKS.eq(schedule_21["tenant_id"], tenant_t21, "T21 schedule tenant echo")
    CHECKS.eq(schedule_21["factory_id"], factory_t21, "T21 schedule factory echo")
    CHECKS.eq(schedule_21["cadence_days"], 1, "T21 schedule cadence echo")
    CHECKS.eq(schedule_21["lookback_days"], 10, "T21 schedule lookback echo")
    CHECKS.eq(schedule_21["enabled"], True, "T21 schedule enabled echo")
    CHECKS.eq(schedule_21["last_generated_at"], None, "T21 schedule not yet generated")
    CHECKS.ok(
        isinstance(schedule_21["created_at"], str) and schedule_21["created_at"].endswith("Z"),
        "T21 schedule created_at RFC 3339 UTC",
    )
    CHECKS.ok(
        isinstance(schedule_21["updated_at"], str) and schedule_21["updated_at"].endswith("Z"),
        "T21 schedule updated_at RFC 3339 UTC",
    )

    resp = http("GET", schedule_path, token=member_token_21)
    CHECKS.eq(resp.status, 200, "T21 schedule member read")
    CHECKS.eq(resp.json, schedule_21, "T21 schedule read matches upsert response")

    def t21_deliveries_count() -> int:
        return int(
            psql(
                "SELECT count(*) FROM owner_summary_deliveries "
                f"WHERE tenant_id = '{tenant_t21}' AND factory_id = '{factory_t21}'"
            )
        )

    t21_wait(lambda: t21_deliveries_count() >= 1, "first scheduled delivery")
    resp = http("GET", schedule_path, token=admin_token)
    CHECKS.eq(resp.status, 200, "T21 schedule read after generation")
    CHECKS.ok(
        resp.json["last_generated_at"] is not None
        and resp.json["last_generated_at"].endswith("Z"),
        "T21 schedule last_generated_at recorded",
    )
    first_last_generated = resp.json["last_generated_at"]

    # A repeated PUT keeps last_generated_at (no cadence reset).
    resp = http(
        "PUT",
        schedule_path,
        {"cadence_days": 1, "lookback_days": 10, "enabled": True},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T21 schedule second upsert status")
    CHECKS.eq(
        resp.json["last_generated_at"],
        first_last_generated,
        "T21 schedule upsert preserves last_generated_at",
    )

    time.sleep(1.5)
    CHECKS.eq(
        t21_deliveries_count(),
        1,
        "T21 no duplicate delivery within cadence period",
    )

    resp = http("GET", deliveries_path, token=admin_token)
    CHECKS.eq(resp.status, 200, "T21 deliveries list status")
    CHECKS.eq(len(resp.json["deliveries"]), 1, "T21 one delivery listed")
    delivery_21 = resp.json["deliveries"][0]
    CHECKS.eq(
        set(delivery_21.keys()),
        {
            "delivery_id",
            "tenant_id",
            "factory_id",
            "generated_at",
            "as_of",
            "window_from",
            "lookback_days",
            "summary",
        },
        "T21 delivery exact keys",
    )
    CHECKS.eq(delivery_21["tenant_id"], tenant_t21, "T21 delivery tenant echo")
    CHECKS.eq(delivery_21["factory_id"], factory_t21, "T21 delivery factory echo")
    CHECKS.eq(delivery_21["lookback_days"], 10, "T21 delivery lookback echo")
    CHECKS.eq(delivery_21["generated_at"], delivery_21["as_of"], "T21 delivery generated_at is as_of")
    CHECKS.eq(
        delivery_21["summary"]["tenant_id"],
        tenant_t21,
        "T21 delivery summary tenant",
    )
    CHECKS.eq(
        delivery_21["summary"]["factory_id"],
        factory_t21,
        "T21 delivery summary factory",
    )
    CHECKS.eq(
        delivery_21["summary"]["as_of"],
        delivery_21["as_of"],
        "T21 delivery summary as_of matches",
    )
    CHECKS.eq(
        delivery_21["summary"]["lookback_days"],
        10,
        "T21 delivery summary lookback matches",
    )
    CHECKS.eq(
        delivery_21["summary"]["window_from"],
        delivery_21["window_from"],
        "T21 delivery summary window_from matches",
    )
    CHECKS.eq(
        delivery_21["summary"]["pm_overdue"],
        {"count": 2, "oldest_days_overdue": 3},
        "T21 delivery summary pm_overdue",
    )
    CHECKS.eq(
        delivery_21["summary"]["pm_completion"]["due_count"],
        5,
        "T21 delivery summary pm due count",
    )
    CHECKS.eq(
        delivery_21["summary"]["pm_completion"]["completed_count"],
        3,
        "T21 delivery summary pm completed count",
    )

    # The stored snapshot equals a fresh read at the same as_of.
    resp = http(
        "GET",
        f"{summary_path}?lookback_days=10&as_of={urllib.parse.quote(delivery_21['as_of'])}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T21 summary at delivery as_of status")
    CHECKS.eq(resp.json, delivery_21["summary"], "T21 delivery snapshot equals fresh read")

    resp = http("GET", deliveries_path, token=outsider_token_21)
    assert_error(resp, 403, "forbidden", "T21 deliveries outsider denied")
    resp = http("GET", deliveries_path, token=member_token_21)
    CHECKS.eq(resp.status, 200, "T21 deliveries member allowed")

    # Force the schedule due again by backdating last_generated_at, then
    # confirm the worker generates a second distinct delivery.
    psql(
        "UPDATE owner_summary_schedules SET last_generated_at = now() - interval '2 days' "
        f"WHERE tenant_id = '{tenant_t21}' AND factory_id = '{factory_t21}'"
    )
    t21_wait(lambda: t21_deliveries_count() >= 2, "second scheduled delivery")
    resp = http("GET", deliveries_path, token=admin_token)
    CHECKS.eq(len(resp.json["deliveries"]), 2, "T21 two deliveries listed")
    CHECKS.ok(
        resp.json["deliveries"][0]["delivery_id"]
        != resp.json["deliveries"][1]["delivery_id"],
        "T21 deliveries have distinct ids",
    )

    # Deliveries list paging.
    resp = http("GET", f"{deliveries_path}?limit=1", token=admin_token)
    CHECKS.eq(resp.status, 200, "T21 deliveries first page status")
    CHECKS.eq(len(resp.json["deliveries"]), 1, "T21 deliveries first page size")
    first_cursor = resp.json["next_cursor"]
    CHECKS.ok(isinstance(first_cursor, str), "T21 deliveries first page cursor present")
    resp = http(
        "GET",
        f"{deliveries_path}?limit=1&cursor={urllib.parse.quote(first_cursor)}",
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T21 deliveries second page status")
    CHECKS.eq(len(resp.json["deliveries"]), 1, "T21 deliveries second page size")
    CHECKS.eq(resp.json["next_cursor"], None, "T21 deliveries second page no cursor")
    resp = http("GET", f"{deliveries_path}?limit=0", token=admin_token)
    assert_error(resp, 400, "invalid_request", "T21 deliveries limit zero")
    resp = http("GET", f"{deliveries_path}?cursor=garbage", token=admin_token)
    assert_error(resp, 400, "invalid_request", "T21 deliveries bad cursor")
    resp = http(
        "GET",
        f"/v1/tenants/{tenant_t21}/factories/{uuid.uuid4()}/reports/summary/deliveries",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T21 deliveries unknown factory")

    # Disabling stops generation even when the cadence is due.
    resp = http(
        "PUT",
        schedule_path,
        {"cadence_days": 1, "lookback_days": 10, "enabled": False},
        token=admin_token,
    )
    CHECKS.eq(resp.status, 200, "T21 schedule disable status")
    CHECKS.eq(resp.json["enabled"], False, "T21 schedule disabled echo")
    psql(
        "UPDATE owner_summary_schedules SET last_generated_at = now() - interval '2 days' "
        f"WHERE tenant_id = '{tenant_t21}' AND factory_id = '{factory_t21}'"
    )
    time.sleep(1.5)
    CHECKS.eq(
        t21_deliveries_count(),
        2,
        "T21 disabled schedule generates no delivery",
    )


    # ------------------------------------------------------------------ 22
    section("22. ODK submission ingestion endpoint")

    admin_token = bootstrap_admin()
    resp = http(
        "POST",
        "/v1/tenants",
        tenant_payload(f"Tenant T22 {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T22 tenant created")
    tenant_t22 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t22}/factories",
        factory_payload(f"Factory T22 A {rid}", timezone="UTC"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T22 factory A created")
    factory_t22 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t22}/factories",
        factory_payload(f"Factory T22 B {rid}", timezone="UTC"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T22 factory B created")
    factory_t22_b = resp.json["id"]
    base22a = f"/v1/tenants/{tenant_t22}/factories/{factory_t22}"
    base22b = f"/v1/tenants/{tenant_t22}/factories/{factory_t22_b}"
    ingest_path = f"{base22a}/ingest/odk/submissions"
    ingest_path_b = f"{base22b}/ingest/odk/submissions"

    resp = http(
        "POST",
        f"{base22a}/assets",
        asset_payload(f"Asset T22 A1 {rid}", f"qr-t22-a1-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T22 asset A1 created")
    asset_t22 = resp.json["id"]
    resp = http(
        "POST",
        f"{base22a}/assets",
        asset_payload(f"Asset T22 A2 {rid}", f"qr-t22-a2-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T22 asset A2 created")
    asset_t22_a2 = resp.json["id"]
    resp = http(
        "POST",
        f"{base22b}/assets",
        asset_payload(f"Asset T22 B1 {rid}", f"qr-t22-b1-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T22 asset B1 created")
    asset_t22_b = resp.json["id"]

    op_t22 = f"{prefix}-t22-op"
    op_token_22 = ensure_actor_token(op_t22)
    ensure_membership(tenant_t22, factory_t22, op_t22, "operator_reporter")
    sup_t22 = f"{prefix}-t22-sup"
    sup_token_22 = ensure_actor_token(sup_t22)
    ensure_membership(tenant_t22, factory_t22, sup_t22, "supervisor_technician")
    out_t22 = f"{prefix}-t22-out"
    out_token_22 = ensure_actor_token(out_t22)
    multi_t22 = f"{prefix}-t22-multi"
    multi_token_22 = ensure_actor_token(multi_t22)
    ensure_membership(tenant_t22, factory_t22, multi_t22, "operator_reporter")
    ensure_membership(tenant_t22, factory_t22, multi_t22, "supervisor_technician")
    opb_t22 = f"{prefix}-t22-opb"
    opb_token_22 = ensure_actor_token(opb_t22)
    ensure_membership(tenant_t22, factory_t22_b, opb_t22, "operator_reporter")

    now22 = datetime.now(timezone.utc).replace(microsecond=0)
    occurred22 = utc_stamp(now22 - timedelta(minutes=2))

    def odk_payload(submission_id, **overrides):
        payload = {
            "submission_id": submission_id,
            "form_version": "breakdown-v1",
            "asset_id": asset_t22,
            "occurred_at": occurred22,
        }
        payload.update(overrides)
        return payload

    # --- Authentication, scope, and role boundaries ---
    resp = http(
        "POST", ingest_path, odk_payload(f"{rid}-t22-noauth"), token=NO_AUTH
    )
    assert_error(resp, 401, "unauthenticated", "T22 ingest unauthenticated")

    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t22}/factories/{uuid.uuid4()}/ingest/odk/submissions",
        odk_payload(f"{rid}-t22-nofactory"),
        token=out_token_22,
    )
    assert_error(resp, 404, "not_found", "T22 ingest unknown factory before role check")

    resp = http(
        "POST", ingest_path, odk_payload(f"{rid}-t22-out"), token=out_token_22
    )
    assert_error(resp, 403, "forbidden", "T22 ingest non-member denied")

    resp = http(
        "POST", ingest_path, odk_payload(f"{rid}-t22-sup"), token=sup_token_22
    )
    assert_error(
        resp, 403, "role_not_allowed", "T22 ingest supervisor role cannot create"
    )

    resp = http(
        "POST",
        ingest_path,
        odk_payload(f"{rid}-t22-multi-norole"),
        token=multi_token_22,
    )
    assert_error(
        resp,
        400,
        "invalid_request",
        "T22 ingest multi-role actor requires actor_role",
    )
    resp = http(
        "POST",
        ingest_path,
        odk_payload(
            f"{rid}-t22-multi-sup", actor_role="supervisor_technician"
        ),
        token=multi_token_22,
    )
    assert_error(
        resp,
        403,
        "role_not_allowed",
        "T22 ingest explicit non-operator role rejected",
    )
    resp = http(
        "POST",
        ingest_path,
        odk_payload(f"{rid}-t22-actor-mismatch", actor_id=sup_t22),
        token=op_token_22,
    )
    assert_error(
        resp, 403, "forbidden", "T22 ingest actor_id mismatch denied"
    )
    resp = http(
        "POST",
        ingest_path,
        odk_payload(f"{rid}-t22-role-not-held", actor_role="owner_manager"),
        token=op_token_22,
    )
    assert_error(
        resp, 403, "forbidden", "T22 ingest unheld actor_role denied"
    )

    # None of the rejected requests may create tickets or ledger rows.
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE factory_id = '{factory_t22}'"),
        "0",
        "T22 rejected ingest created no tickets",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE factory_id = '{factory_t22}' AND event_id LIKE 'odk:%'"
        ),
        "0",
        "T22 rejected ingest created no ledger rows",
    )

    # --- Strict body validation, including raw-evidence field rejection ---
    bad_payloads = [
        ("unknown photo field", {**odk_payload(f"{rid}-t22-photo"), "photo_url": "https://example.invalid/p.jpg"}),
        ("unknown raw answers", {**odk_payload(f"{rid}-t22-answers"), "answers": {"q1": "still down"}}),
        ("unknown device metadata", {**odk_payload(f"{rid}-t22-device"), "device_id": "collect-1"}),
        ("unknown photo base64", {**odk_payload(f"{rid}-t22-b64"), "photo_base64": "AAAA"}),
        ("missing submission_id", {"form_version": "breakdown-v1", "asset_id": asset_t22, "occurred_at": occurred22}),
        ("empty submission_id", odk_payload("   ")),
        ("submission_id slash", odk_payload(f"{rid}/t22-bad")),
        ("submission_id inner space", odk_payload(f"{rid} t22 bad")),
        ("submission_id too long", odk_payload("a" * 197)),
        ("empty form_version", odk_payload(f"{rid}-t22-fv1", form_version="   ")),
        ("form_version too long", odk_payload(f"{rid}-t22-fv2", form_version="v" * 201)),
        ("form_version control char", odk_payload(f"{rid}-t22-fv3", form_version="v1\u0001")),
        ("bad asset uuid", odk_payload(f"{rid}-t22-badasset", asset_id="not-a-uuid")),
        ("missing occurred_at", {"submission_id": f"{rid}-t22-nooccur", "form_version": "breakdown-v1", "asset_id": asset_t22}),
        ("bad occurred_at", odk_payload(f"{rid}-t22-badtime", occurred_at="2026-12-30 10:00:00")),
        (
            "future occurred_at",
            odk_payload(
                f"{rid}-t22-future",
                occurred_at=utc_stamp(now22 + timedelta(days=1)),
            ),
        ),
    ]
    for label, payload in bad_payloads:
        resp = http("POST", ingest_path, payload, token=op_token_22)
        assert_error(resp, 400, "invalid_request", f"T22 ingest {label}")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE factory_id = '{factory_t22}'"),
        "0",
        "T22 validation failures created no tickets",
    )
    CHECKS.eq(
        psql(
            "SELECT count(*) FROM event_ledger "
            f"WHERE factory_id = '{factory_t22}' AND event_id LIKE 'odk:%'"
        ),
        "0",
        "T22 validation failures created no ledger rows",
    )

    # --- Successful ingest: event id derived, source refs stored ---
    sub1 = f"uuid:{rid}-t22-sub-1"
    event1 = f"odk:{sub1}"
    payload1 = odk_payload(sub1)
    resp = http("POST", ingest_path, payload1, token=op_token_22)
    body1 = assert_applied(resp, 201, event1, False, "T22 valid ingest")
    ticket1 = body1["ticket"]["id"]
    uuid.UUID(ticket1)
    CHECKS.eq(body1["ticket"]["asset_id"], asset_t22, "T22 ingest ticket asset")
    CHECKS.eq(body1["ticket"]["status"], "New", "T22 ingest ticket status New")
    CHECKS.eq(body1["ticket"]["cycle_no"], 1, "T22 ingest ticket cycle 1")
    CHECKS.eq(body1["ticket"]["tenant_id"], tenant_t22, "T22 ingest ticket tenant")
    CHECKS.eq(body1["ticket"]["factory_id"], factory_t22, "T22 ingest ticket factory")
    CHECKS.eq(body1["ticket"]["created_at"], occurred22, "T22 ingest ticket created_at equals occurred_at")
    CHECKS.eq(
        psql(
            "SELECT event_id || '|' || event_type || '|' || actor_id || '|' || actor_role "
            "|| '|' || source_submission_id || '|' || source_form_version || '|' || outcome "
            f"FROM event_ledger WHERE event_id = '{event1}'"
        ),
        f"{event1}|ticket.created|{op_t22}|operator_reporter|{sub1}|breakdown-v1|applied",
        "T22 ingest ledger row carries derived event id and source refs",
    )
    CHECKS.eq(
        psql(
            "SELECT (payload->>'source_submission_id') || '|' || (payload->>'source_form_version') "
            f"FROM projection_outbox WHERE event_id = '{event1}'"
        ),
        f"{sub1}|breakdown-v1",
        "T22 ingest projection outbox carries source refs",
    )

    # --- Idempotent replay and conflicting payloads ---
    resp = http("POST", ingest_path, payload1, token=op_token_22)
    replay1 = assert_applied(resp, 200, event1, True, "T22 ingest replay")
    CHECKS.eq(replay1["ticket"], body1["ticket"], "T22 ingest replay snapshot identical")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = '{event1}'"),
        "1",
        "T22 replay adds no ledger row",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE asset_id = '{asset_t22}'"),
        "1",
        "T22 replay adds no ticket row",
    )
    for label, overrides in [
        ("different occurred_at", {"occurred_at": utc_stamp(now22 - timedelta(minutes=3))}),
        ("different form_version", {"form_version": "breakdown-v2"}),
        ("different asset", {"asset_id": asset_t22_a2}),
        ("different actor", {"actor_id": multi_t22, "actor_role": "operator_reporter"}),
    ]:
        token = multi_token_22 if label == "different actor" else op_token_22
        resp = http(
            "POST", ingest_path, {**payload1, **overrides}, token=token
        )
        assert_error(
            resp, 409, "event_id_conflict", f"T22 replay conflict with {label}"
        )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE asset_id = '{asset_t22_a2}'"),
        "0",
        "T22 conflicting replay created no second ticket",
    )

    # --- Explicit matching actor assertion and boundary lengths ---
    sub2 = ("o" + rid + "x" * 196)[:196]
    event2 = f"odk:{sub2}"
    payload2 = odk_payload(
        sub2,
        asset_id=asset_t22_a2,
        form_version="  breakdown-v2  ",
        actor_id=op_t22,
        actor_role="operator_reporter",
    )
    resp = http("POST", ingest_path, payload2, token=op_token_22)
    body2 = assert_applied(resp, 201, event2, False, "T22 ingest boundary submission id")
    CHECKS.eq(len(sub2), 196, "T22 boundary submission id length")
    CHECKS.eq(len(event2), 200, "T22 boundary derived event id length")
    CHECKS.eq(body2["ticket"]["asset_id"], asset_t22_a2, "T22 boundary ingest asset")
    CHECKS.eq(
        psql(
            "SELECT source_form_version FROM event_ledger "
            f"WHERE event_id = '{event2}'"
        ),
        "breakdown-v2",
        "T22 form_version is trimmed before storing",
    )

    sub_multi = f"{rid}-t22-multi-ok"
    resp = http(
        "POST",
        ingest_path,
        odk_payload(sub_multi, actor_role="operator_reporter"),
        token=multi_token_22,
    )
    body_multi = assert_applied(
        resp, 201, f"odk:{sub_multi}", False, "T22 multi-role actor with explicit operator role"
    )
    CHECKS.eq(body_multi["ticket"]["status"], "New", "T22 multi-role ingest ticket status")

    # --- Source-submission uniqueness shared with the generic ticket endpoint ---
    src_a = f"src-{rid}-t22-a"
    resp = http(
        "POST",
        f"{base22a}/tickets",
        ticket_payload(
            f"{prefix}-t22-src-ticket",
            asset_t22,
            "operator_reporter",
            ts(0),
            op_t22,
            source_submission_id=src_a,
            source_form_version="form-v1",
        ),
        token=op_token_22,
    )
    assert_applied(
        resp, 201, f"{prefix}-t22-src-ticket", False, "T22 generic ticket with source ref"
    )
    resp = http(
        "POST",
        ingest_path,
        odk_payload(src_a, occurred_at=utc_stamp(now22 - timedelta(minutes=1))),
        token=op_token_22,
    )
    dup_body = assert_error(
        resp,
        409,
        "source_submission_conflict",
        "T22 ingest rejects source submission already used by a ticket",
    )
    CHECKS.eq(
        dup_body["error"]["details"].get("source_submission_id"),
        src_a,
        "T22 source conflict detail names the submission",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM event_ledger WHERE event_id = 'odk:{src_a}'"),
        "0",
        "T22 source conflict writes no ledger row for the derived event id",
    )

    sub4 = f"uuid:{rid}-t22-sub-4"
    resp = http("POST", ingest_path, odk_payload(sub4), token=op_token_22)
    assert_applied(resp, 201, f"odk:{sub4}", False, "T22 ingest sub4")
    resp = http(
        "POST",
        f"{base22a}/tickets",
        ticket_payload(
            f"{prefix}-t22-src-reuse",
            asset_t22_a2,
            "operator_reporter",
            ts(1),
            op_t22,
            source_submission_id=sub4,
            source_form_version="form-v1",
        ),
        token=op_token_22,
    )
    assert_error(
        resp,
        409,
        "source_submission_conflict",
        "T22 generic ticket rejects source submission already ingested",
    )

    # --- Cross-factory behaviour ---
    resp = http(
        "POST",
        ingest_path_b,
        odk_payload(f"{rid}-t22-b-a1", asset_id=asset_t22),
        token=opb_token_22,
    )
    assert_error(
        resp, 404, "not_found", "T22 ingest asset from another factory is not found"
    )
    sub5 = f"uuid:{rid}-t22-sub-5"
    resp = http(
        "POST",
        ingest_path_b,
        odk_payload(sub5, asset_id=asset_t22_b),
        token=opb_token_22,
    )
    body5 = assert_applied(
        resp, 201, f"odk:{sub5}", False, "T22 ingest in factory B"
    )
    CHECKS.eq(body5["ticket"]["factory_id"], factory_t22_b, "T22 factory B ingest ticket factory")
    CHECKS.eq(body5["ticket"]["asset_id"], asset_t22_b, "T22 factory B ingest ticket asset")
    resp = http(
        "POST",
        ingest_path_b,
        odk_payload(sub1, asset_id=asset_t22_b),
        token=opb_token_22,
    )
    assert_error(
        resp,
        409,
        "event_id_conflict",
        "T22 same submission id in another factory conflicts on derived event id",
    )

    # Reading the created ticket through the normal ticket API still works.
    resp = http("GET", f"{base22a}/tickets/{ticket1}", token=op_token_22)
    CHECKS.eq(resp.status, 200, "T22 ingested ticket readable via ticket API")
    CHECKS.eq(resp.json["id"], ticket1, "T22 read ticket id matches")
    CHECKS.eq(resp.json["status"], "New", "T22 read ticket remains New")


    # ------------------------------------------------------------------ 23
    section("23. Production-mode gating and lifecycle action interface")

    admin_token = bootstrap_admin()

    def compact_applied(resp, status, label):
        CHECKS.eq(resp.status, status, f"{label}: HTTP status")
        body = resp.json
        CHECKS.ok(isinstance(body, dict), f"{label}: JSON object body")
        CHECKS.eq(body.get("outcome"), "applied", f"{label}: outcome")
        CHECKS.eq(body.get("replayed"), False, f"{label}: replayed flag")
        snapshot = body.get("ticket") if isinstance(body, dict) else None
        CHECKS.ok(isinstance(snapshot, dict), f"{label}: ticket snapshot present")
        return body

    def prod_send(method, path, payload=None, headers=None, timeout=5.0):
        hdrs = dict(headers or {})
        data = None
        if payload is not None:
            data = json.dumps(payload).encode("utf-8")
            hdrs.setdefault("Content-Type", "application/json")
        req = urllib.request.Request(
            "http://127.0.0.1:8081" + path, data=data, headers=hdrs, method=method
        )
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                out = {key.lower(): value for key, value in resp.headers.items()}
                return HttpResponse(resp.status, out, resp.read())
        except urllib.error.HTTPError as exc:
            out = {key.lower(): value for key, value in exc.headers.items()}
            return HttpResponse(exc.code, out, exc.read())
        except Exception as exc:
            return HttpResponse(0, {}, str(exc).encode("utf-8"))

    def docker_force_rm(name):
        subprocess.run(
            ["docker", "rm", "-f", name],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=60.0,
        )

    # --- Production mode fails closed when FB_BOOTSTRAP_TOKEN is set ---
    prod_secret = "prod-gate-" + uuid.uuid4().hex
    proc = compose(
        "run",
        "--rm",
        "--no-deps",
        "-e",
        "FB_ENV=production",
        "-e",
        f"FB_BOOTSTRAP_TOKEN={prod_secret}",
        "api",
        timeout=120.0,
    )
    prod_output = (proc.stdout or "") + (proc.stderr or "")
    CHECKS.ok(
        proc.returncode != 0,
        f"T23 production mode with bootstrap token exits non-zero "
        f"(rc={proc.returncode}): {prod_output[-400:]}",
    )
    CHECKS.ok(
        "FB_BOOTSTRAP_TOKEN" in prod_output,
        f"T23 production mode refusal mentions FB_BOOTSTRAP_TOKEN: {prod_output[-400:]}",
    )

    # --- Production mode with an empty bootstrap token serves hardened API ---
    # The transient container's workers tick once at startup (1-hour poll
    # intervals), then sleep. Any work they touch is safe alongside the main
    # stack's workers: projection claims rows with FOR UPDATE SKIP LOCKED,
    # escalation locks ticket/cycle rows FOR UPDATE and inserts events with
    # ON CONFLICT DO NOTHING, owner-summary locks the schedule row FOR UPDATE,
    # and migrations are serialized by a session advisory lock (verified from
    # infra code: projection.rs, escalation.rs, owner_summary.rs, db.rs).
    prod_name = f"factoryboy-prodgate-{rid}"
    prod_tail = (
        "-d",
        "--no-deps",
        "--name",
        prod_name,
        "--publish",
        "127.0.0.1:8081:8081",
        "-e",
        "FB_ENV=production",
        "-e",
        "FB_BOOTSTRAP_TOKEN=",
        "-e",
        "FB_HTTP_ADDR=0.0.0.0:8081",
        "-e",
        "FB_PROJECTION_POLL_MS=3600000",
        "-e",
        "FB_ESCALATION_POLL_MS=3600000",
        "-e",
        "FB_SUMMARY_POLL_MS=3600000",
        "api",
    )
    try:
        start = compose("run", "--rm", *prod_tail, timeout=120.0)
        if start.returncode != 0:
            # Some Compose versions reject --rm together with -d; retry without it.
            docker_force_rm(prod_name)
            start = compose("run", *prod_tail, timeout=120.0)
        start_output = (start.stdout or "") + (start.stderr or "")
        CHECKS.ok(
            start.returncode == 0 and bool((start.stdout or "").strip()),
            f"T23 production API container starts detached: {start_output[-400:]}",
        )
        health = prod_send("GET", "/healthz")
        deadline = time.time() + 30.0
        while health.status != 200 and time.time() < deadline:
            time.sleep(0.5)
            health = prod_send("GET", "/healthz")
        if health.status != 200:
            logs = subprocess.run(
                ["docker", "logs", prod_name],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=30.0,
            )
            raise AssertionError(
                f"T23 production API /healthz not ready: status={health.status} "
                f"body={health.text()[:300]} "
                f"logs={((logs.stdout or '') + (logs.stderr or ''))[-600:]}"
            )
        CHECKS.eq(health.status, 200, "T23 production API /healthz responds 200")
        resp = prod_send(
            "POST", "/v1/auth/bootstrap", payload={"actor_id": f"prod-gate-{rid}"}
        )
        assert_error(resp, 403, "bootstrap_disabled", "T23 production bootstrap disabled")
        resp = prod_send(
            "GET", "/v1/tenants", headers={"Authorization": "Bearer bogus-prod-token"}
        )
        assert_error(resp, 401, "unauthenticated", "T23 production rejects bogus token")
        resp = prod_send("GET", "/readyz")
        CHECKS.eq(
            (resp.status, (resp.json or {}).get("status")),
            (200, "ok"),
            "T23 production /readyz reports status ok",
        )
    finally:
        docker_force_rm(prod_name)

    # --- Production first-admin provisioning CLI (S2) ---
    cli_admin = f"t23-cli-admin-{rid}"
    proc = compose(
        "run", "--rm", "--no-deps", "api", "create-admin", cli_admin, timeout=120.0
    )
    cli_out = proc.stdout or ""
    cli_err = proc.stderr or ""
    CHECKS.eq(proc.returncode, 0, f"T23 create-admin exits 0: {cli_err[-400:]}")
    try:
        issued = json.loads(cli_out.strip().splitlines()[-1])
    except Exception as exc:
        raise AssertionError(
            f"T23 create-admin stdout is not JSON: {cli_out!r} ({exc})"
        )
    CHECKS.eq(
        issued.get("actor", {}).get("actor_id"),
        cli_admin,
        "T23 create-admin actor id",
    )
    CHECKS.eq(
        issued.get("actor", {}).get("is_admin"),
        True,
        "T23 create-admin actor is_admin true",
    )
    cli_token = issued.get("token", "")
    CHECKS.ok(
        isinstance(cli_token, str) and cli_token.startswith("fb_"),
        "T23 create-admin returns a bearer token once",
    )
    resp = http("GET", "/v1/me", token=cli_token)
    CHECKS.eq(resp.status, 200, "T23 create-admin token accepted by GET /v1/me")
    CHECKS.eq(resp.json.get("actor_id"), cli_admin, "T23 create-admin /v1/me actor_id")
    CHECKS.eq(resp.json.get("is_admin"), True, "T23 create-admin /v1/me is_admin true")

    prod_cli_admin = f"t23-prod-cli-admin-{rid}"
    proc = compose(
        "run",
        "--rm",
        "--no-deps",
        "-e",
        "FB_ENV=production",
        "-e",
        "FB_BOOTSTRAP_TOKEN=",
        "api",
        "create-admin",
        prod_cli_admin,
        timeout=120.0,
    )
    CHECKS.eq(
        proc.returncode,
        0,
        f"T23 create-admin works with FB_ENV=production and empty bootstrap token: "
        f"{(proc.stderr or '')[-400:]}",
    )
    prod_cli_token = ""
    try:
        prod_issued = json.loads((proc.stdout or "").strip().splitlines()[-1])
        prod_cli_token = prod_issued.get("token", "")
    except Exception as exc:
        raise AssertionError(
            f"T23 production create-admin stdout is not JSON: {proc.stdout!r} ({exc})"
        )
    resp = http("GET", "/v1/me", token=prod_cli_token)
    CHECKS.eq(
        (resp.status, resp.json.get("is_admin"), resp.json.get("actor_id")),
        (200, True, prod_cli_admin),
        "T23 production create-admin token authenticates as admin",
    )

    proc = compose(
        "run", "--rm", "--no-deps", "api", "create-admin", "bad actor id", timeout=120.0
    )
    CHECKS.ok(
        proc.returncode != 0,
        f"T23 create-admin rejects an actor_id containing a space (rc={proc.returncode})",
    )

    # --- Action page shell ---
    resp = http("GET", "/action", token=NO_AUTH)
    CHECKS.eq(resp.status, 200, "T23 GET /action responds 200 without auth")
    action_body = resp.text()
    CHECKS.ok(
        "text/html" in (resp.header("content-type") or ""),
        "T23 GET /action content-type is text/html",
    )
    CHECKS.ok(
        "http://" not in action_body and "https://" not in action_body,
        "T23 GET /action contains no external http(s) resource URLs",
    )
    CHECKS.ok(
        "<title>FactoryBoy Lifecycle Actions</title>" in action_body,
        "T23 GET /action contains page title",
    )
    CHECKS.ok(
        "sessionStorage" in action_body and 'type="password"' in action_body,
        "T23 GET /action contains token input and sessionStorage note",
    )
    CHECKS.ok(
        resp.header("x-content-type-options") == "nosniff"
        and resp.header("referrer-policy") == "no-referrer"
        and resp.header("cache-control") == "no-store"
        and "default-src 'none'" in (resp.header("content-security-policy") or "")
        and "frame-ancestors 'none'" in (resp.header("content-security-policy") or ""),
        "T23 GET /action sets nosniff, no-referrer, no-store, and CSP headers",
    )

    # --- GET /v1/me is authenticated and self-scoped ---
    resp = http("GET", "/v1/me", token=NO_AUTH)
    assert_error(resp, 401, "unauthenticated", "T23 GET /v1/me without auth")

    resp = http("POST", "/v1/tenants", tenant_payload(f"Tenant T23 {rid}"), token=admin_token)
    CHECKS.eq(resp.status, 201, "T23 tenant created")
    tenant_t23 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t23}/factories",
        factory_payload(f"Factory T23 {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T23 factory created")
    factory_t23 = resp.json["id"]
    base_t23 = f"/v1/tenants/{tenant_t23}/factories/{factory_t23}"
    resp = http(
        "POST",
        f"{base_t23}/assets",
        asset_payload(f"Asset T23 {rid}", f"QR-T23-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T23 asset created")
    asset_t23 = resp.json["id"]

    op_t23 = f"t23-op-{rid}"
    sup_t23 = f"t23-sup-{rid}"
    owner_t23 = f"t23-owner-{rid}"

    def create_actor_t23(actor_id):
        return _send(
            "POST",
            "/v1/actors",
            payload={"actor_id": actor_id},
            headers=_admin_headers(),
        )

    resp = create_actor_t23(op_t23)
    CHECKS.eq(resp.status, 201, "T23 operator actor created")
    op_t23_token = resp.json["token"]
    resp = create_actor_t23(sup_t23)
    CHECKS.eq(resp.status, 201, "T23 supervisor actor created")
    sup_t23_token = resp.json["token"]
    resp = create_actor_t23(owner_t23)
    CHECKS.eq(resp.status, 201, "T23 owner actor created")
    owner_t23_token = resp.json["token"]

    for actor_id, role in (
        (op_t23, "operator_reporter"),
        (sup_t23, "supervisor_technician"),
        (owner_t23, "owner_manager"),
    ):
        resp = http(
            "POST",
            f"{base_t23}/memberships",
            {"actor_id": actor_id, "role": role},
            token=admin_token,
        )
        CHECKS.eq(resp.status, 200, f"T23 assign {role}")

    resp = http("GET", "/v1/me", token=op_t23_token)
    CHECKS.eq(resp.status, 200, "T23 GET /v1/me for non-admin actor")
    CHECKS.eq(resp.json.get("actor_id"), op_t23, "T23 /v1/me actor_id")
    CHECKS.eq(resp.json.get("is_admin"), False, "T23 /v1/me is_admin false")
    op_memberships = resp.json.get("memberships", [])
    CHECKS.eq(len(op_memberships), 1, "T23 /v1/me returns only the caller's membership")
    CHECKS.eq(
        (
            op_memberships[0].get("actor_id"),
            op_memberships[0].get("tenant_id"),
            op_memberships[0].get("factory_id"),
            op_memberships[0].get("role"),
        ),
        (op_t23, tenant_t23, factory_t23, "operator_reporter"),
        "T23 /v1/me membership fields",
    )
    CHECKS.ok(
        all(m.get("actor_id") != sup_t23 for m in op_memberships),
        "T23 /v1/me excludes another actor's membership",
    )
    resp = http("GET", f"/v1/actors/{op_t23}/memberships", token=admin_token)
    CHECKS.eq(resp.status, 200, "T23 admin lists operator memberships")
    CHECKS.eq(
        op_memberships,
        resp.json.get("memberships"),
        "T23 /v1/me matches admin-visible memberships for the same actor",
    )

    # --- Page-contract lifecycle flow with web:<uuid> event IDs ---
    create_event = f"web:{uuid.uuid4()}"
    resp = http(
        "POST",
        f"{base_t23}/tickets",
        ticket_payload(create_event, asset_t23, "operator_reporter", ts(800), op_t23),
        token=op_t23_token,
    )
    body = compact_applied(resp, 201, "T23 operator web create")
    t23_ticket = body["ticket"]["id"]
    CHECKS.eq(
        (body["ticket"]["status"], body["ticket"]["cycle_no"]),
        ("New", 1),
        "T23 ticket starts New at cycle 1",
    )
    trans_t23 = f"{base_t23}/tickets/{t23_ticket}/transitions"

    # Role mismatch: operator cannot claim the supervisor role.
    resp = http(
        "POST",
        trans_t23,
        {
            "event_id": f"web:{uuid.uuid4()}",
            "event_type": "ticket.acknowledged",
            "occurred_at": ts(805),
            "expected_status": "New",
            "expected_cycle_no": 1,
            "actor_role": "supervisor_technician",
        },
        token=op_t23_token,
    )
    assert_error(resp, 403, "forbidden", "T23 wrong role is forbidden")

    ack_event = f"web:{uuid.uuid4()}"
    resp = http(
        "POST",
        trans_t23,
        {
            "event_id": ack_event,
            "event_type": "ticket.acknowledged",
            "occurred_at": ts(810),
            "expected_status": "New",
            "expected_cycle_no": 1,
            "actor_role": "supervisor_technician",
        },
        token=sup_t23_token,
    )
    body = compact_applied(resp, 200, "T23 supervisor web acknowledge")
    CHECKS.eq(body["ticket"]["status"], "Acknowledged", "T23 ticket Acknowledged")
    CHECKS.eq(
        psql(
            "SELECT actor_id || '|' || actor_role FROM event_ledger "
            f"WHERE event_id = '{ack_event}'"
        ),
        f"{sup_t23}|supervisor_technician",
        "T23 web event ledger attributes supervisor actor and role",
    )

    resp = http(
        "POST",
        trans_t23,
        {
            "event_id": f"web:{uuid.uuid4()}",
            "event_type": "ticket.acknowledged",
            "occurred_at": ts(815),
            "expected_status": "New",
            "expected_cycle_no": 1,
            "actor_role": "supervisor_technician",
        },
        token=sup_t23_token,
    )
    assert_error(resp, 409, "stale_ticket_state", "T23 stale expected_status rejected")

    resp = http(
        "POST",
        trans_t23,
        {
            "event_id": f"web:{uuid.uuid4()}",
            "event_type": "ticket.resolved",
            "occurred_at": ts(816),
            "expected_status": "Acknowledged",
            "expected_cycle_no": 2,
            "actor_role": "supervisor_technician",
        },
        token=sup_t23_token,
    )
    assert_error(resp, 409, "stale_ticket_state", "T23 stale expected_cycle_no rejected")

    resolve_event = f"web:{uuid.uuid4()}"
    resp = http(
        "POST",
        trans_t23,
        {
            "event_id": resolve_event,
            "event_type": "ticket.resolved",
            "occurred_at": ts(820),
            "expected_status": "Acknowledged",
            "expected_cycle_no": 1,
            "actor_role": "supervisor_technician",
        },
        token=sup_t23_token,
    )
    body = compact_applied(resp, 200, "T23 supervisor web resolve")
    CHECKS.eq(body["ticket"]["status"], "Resolved", "T23 ticket Resolved")

    verify_event = f"web:{uuid.uuid4()}"
    resp = http(
        "POST",
        trans_t23,
        {
            "event_id": verify_event,
            "event_type": "ticket.verified",
            "occurred_at": ts(830),
            "expected_status": "Resolved",
            "expected_cycle_no": 1,
            "actor_role": "operator_reporter",
        },
        token=op_t23_token,
    )
    body = compact_applied(resp, 200, "T23 operator web verify")
    CHECKS.eq(body["ticket"]["status"], "Verified", "T23 ticket Verified")

    reopen_event = f"web:{uuid.uuid4()}"
    resp = http(
        "POST",
        trans_t23,
        {
            "event_id": reopen_event,
            "event_type": "ticket.reopened",
            "reason": "recurrence",
            "occurred_at": ts(840),
            "expected_status": "Verified",
            "expected_cycle_no": 1,
            "actor_role": "owner_manager",
        },
        token=owner_t23_token,
    )
    body = compact_applied(resp, 200, "T23 owner web reopen recurrence")
    CHECKS.eq(
        (body["ticket"]["status"], body["ticket"]["cycle_no"]),
        ("Reopened", 2),
        "T23 reopen with recurrence increments cycle to 2",
    )

    resp = http("GET", "/v1/me", token=admin_token)
    CHECKS.eq(resp.status, 200, "T23 admin GET /v1/me")
    CHECKS.eq(resp.json.get("is_admin"), True, "T23 admin /v1/me is_admin true")
    CHECKS.eq(resp.json.get("actor_id"), ADMIN_ACTOR_ID, "T23 admin /v1/me actor_id")

    # ------------------------------------------------------------------ 24
    section("24. Reporter attribution for ODK ingestion")

    admin_token = bootstrap_admin()
    resp = http(
        "POST",
        "/v1/tenants",
        tenant_payload(f"Tenant T24 {rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T24 tenant created")
    tenant_t24 = resp.json["id"]
    resp = http(
        "POST",
        f"/v1/tenants/{tenant_t24}/factories",
        factory_payload(f"Factory T24 A {rid}", timezone="UTC"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T24 factory created")
    factory_t24 = resp.json["id"]
    base_t24 = f"/v1/tenants/{tenant_t24}/factories/{factory_t24}"
    resp = http(
        "POST",
        f"{base_t24}/assets",
        asset_payload(f"Asset T24 A1 {rid}", f"qr-t24-a1-{rid}"),
        token=admin_token,
    )
    CHECKS.eq(resp.status, 201, "T24 asset created")
    asset_t24 = resp.json["id"]
    ingest_t24 = f"{base_t24}/ingest/odk/submissions"

    svc_t24 = f"{prefix}-t24-svc"
    rep_a_t24 = f"{prefix}-t24-rep-a"
    rep_b_t24 = f"{prefix}-t24-rep-b"
    nonop_t24 = f"{prefix}-t24-nonop"
    svc_token_24 = ensure_actor_token(svc_t24)
    rep_a_token_24 = ensure_actor_token(rep_a_t24)
    ensure_actor_token(rep_b_t24)
    ensure_actor_token(nonop_t24)
    for actor_id, role in (
        (svc_t24, "operator_reporter"),
        (rep_a_t24, "operator_reporter"),
        (rep_b_t24, "operator_reporter"),
        (nonop_t24, "supervisor_technician"),
    ):
        resp = http(
            "POST",
            f"{base_t24}/memberships",
            {"actor_id": actor_id, "role": role},
            token=admin_token,
        )
        CHECKS.eq(resp.status, 200, f"T24 assign {role} to {actor_id}")

    # --- Admin-only ingest-service flag management ---
    resp = http(
        "POST",
        f"/v1/actors/{svc_t24}/ingest-service",
        token=rep_a_token_24,
    )
    assert_error(resp, 403, "forbidden", "T24 non-admin cannot enable ingest service")
    resp = http(
        "DELETE",
        f"/v1/actors/{svc_t24}/ingest-service",
        token=rep_a_token_24,
    )
    assert_error(resp, 403, "forbidden", "T24 non-admin cannot disable ingest service")
    resp = http(
        "POST",
        f"/v1/actors/{prefix}-t24-unknown/ingest-service",
        token=admin_token,
    )
    assert_error(resp, 404, "not_found", "T24 enable unknown actor is not found")

    resp = http("POST", f"/v1/actors/{svc_t24}/ingest-service", token=admin_token)
    CHECKS.eq(resp.status, 200, "T24 admin enables ingest service")
    CHECKS.eq(
        (resp.json.get("actor_id"), resp.json.get("is_ingest_service")),
        (svc_t24, True),
        "T24 enable response body",
    )
    resp = http("POST", f"/v1/actors/{svc_t24}/ingest-service", token=admin_token)
    CHECKS.eq(resp.status, 200, "T24 enabling ingest service is idempotent")
    CHECKS.eq(resp.json.get("is_ingest_service"), True, "T24 re-enable stays true")

    resp = http("GET", "/v1/me", token=svc_token_24)
    CHECKS.eq(resp.status, 200, "T24 GET /v1/me for ingest service actor")
    CHECKS.eq(
        resp.json.get("is_ingest_service"),
        True,
        "T24 /v1/me shows is_ingest_service true",
    )
    CHECKS.eq(resp.json.get("is_admin"), False, "T24 ingest service actor is not admin")
    resp = http("GET", "/v1/me", token=rep_a_token_24)
    CHECKS.eq(resp.status, 200, "T24 GET /v1/me for reporter actor")
    CHECKS.eq(
        resp.json.get("is_ingest_service"),
        False,
        "T24 /v1/me shows is_ingest_service false",
    )

    now24 = datetime.now(timezone.utc).replace(microsecond=0)
    occurred24 = utc_stamp(now24 - timedelta(minutes=2))

    def t24_payload(submission_id, **overrides):
        payload = {
            "submission_id": submission_id,
            "form_version": "breakdown-v1",
            "asset_id": asset_t24,
            "occurred_at": occurred24,
            "actor_role": "operator_reporter",
        }
        payload.update(overrides)
        return payload

    # --- Ingest-service token attributes to reporter A, replays, conflicts ---
    sub_a = f"uuid:{rid}-t24-sub-a"
    event_a = f"odk:{sub_a}"
    payload_a = t24_payload(sub_a, reporter=rep_a_t24)
    resp = http("POST", ingest_t24, payload_a, token=svc_token_24)
    body_a = assert_applied(
        resp, 201, event_a, False, "T24 service token ingests reporter A"
    )
    ticket_a = body_a["ticket"]["id"]
    CHECKS.eq(
        psql(
            "SELECT actor_id || '|' || actor_role FROM event_ledger "
            f"WHERE event_id = '{event_a}'"
        ),
        f"{rep_a_t24}|operator_reporter",
        "T24 ledger attributes reporter A as operator_reporter",
    )

    resp = http("POST", ingest_t24, payload_a, token=svc_token_24)
    replay_a = assert_applied(
        resp, 200, event_a, True, "T24 replay reporter A via service token"
    )
    CHECKS.eq(replay_a["ticket"]["id"], ticket_a, "T24 replay returns the same ticket")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE asset_id = '{asset_t24}'"),
        "1",
        "T24 replay adds no ticket row",
    )

    resp = http(
        "POST",
        ingest_t24,
        t24_payload(sub_a, reporter=rep_b_t24),
        token=svc_token_24,
    )
    assert_error(
        resp,
        409,
        "event_id_conflict",
        "T24 same submission with reporter B conflicts on event_id",
    )

    # --- Without a reporter (or blank) the token actor is attributed ---
    sub_none = f"uuid:{rid}-t24-sub-none"
    event_none = f"odk:{sub_none}"
    resp = http("POST", ingest_t24, t24_payload(sub_none), token=svc_token_24)
    assert_applied(
        resp, 201, event_none, False, "T24 service token ingest without reporter"
    )
    CHECKS.eq(
        psql(
            "SELECT actor_id || '|' || actor_role FROM event_ledger "
            f"WHERE event_id = '{event_none}'"
        ),
        f"{svc_t24}|operator_reporter",
        "T24 ledger without reporter attributes the token actor",
    )

    sub_blank = f"uuid:{rid}-t24-sub-blank"
    event_blank = f"odk:{sub_blank}"
    resp = http(
        "POST",
        ingest_t24,
        t24_payload(sub_blank, reporter="   "),
        token=svc_token_24,
    )
    assert_applied(
        resp, 201, event_blank, False, "T24 blank reporter treated as absent"
    )
    CHECKS.eq(
        psql(
            "SELECT actor_id || '|' || actor_role FROM event_ledger "
            f"WHERE event_id = '{event_blank}'"
        ),
        f"{svc_t24}|operator_reporter",
        "T24 blank reporter attributes the token actor",
    )

    # --- Unknown, non-operator, and malformed reporters are rejected ---
    tickets_before_24 = psql(
        f"SELECT count(*) FROM tickets WHERE factory_id = '{factory_t24}'"
    )
    resp = http(
        "POST",
        ingest_t24,
        t24_payload(
            f"uuid:{rid}-t24-sub-unknown-rep",
            reporter=f"{prefix}-t24-unknown-rep",
        ),
        token=svc_token_24,
    )
    assert_error(resp, 400, "invalid_request", "T24 unknown reporter rejected")
    resp = http(
        "POST",
        ingest_t24,
        t24_payload(f"uuid:{rid}-t24-sub-nonop-rep", reporter=nonop_t24),
        token=svc_token_24,
    )
    assert_error(resp, 400, "invalid_request", "T24 non-operator reporter rejected")
    resp = http(
        "POST",
        ingest_t24,
        t24_payload(f"uuid:{rid}-t24-sub-bad-rep", reporter="bad reporter"),
        token=svc_token_24,
    )
    assert_error(resp, 400, "invalid_request", "T24 malformed reporter rejected")
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE factory_id = '{factory_t24}'"),
        tickets_before_24,
        "T24 rejected reporter cases created no tickets",
    )

    # --- Non-service operator: different reporter 403, self 201 ---
    resp = http(
        "POST",
        ingest_t24,
        t24_payload(f"uuid:{rid}-t24-sub-other", reporter=rep_b_t24),
        token=rep_a_token_24,
    )
    assert_error(
        resp,
        403,
        "forbidden",
        "T24 non-service actor cannot attribute to another reporter",
    )
    sub_self = f"uuid:{rid}-t24-sub-self"
    event_self = f"odk:{sub_self}"
    resp = http(
        "POST",
        ingest_t24,
        t24_payload(sub_self, reporter=rep_a_t24),
        token=rep_a_token_24,
    )
    assert_applied(
        resp, 201, event_self, False, "T24 non-service actor may set reporter self"
    )
    CHECKS.eq(
        psql(
            "SELECT actor_id || '|' || actor_role FROM event_ledger "
            f"WHERE event_id = '{event_self}'"
        ),
        f"{rep_a_t24}|operator_reporter",
        "T24 self-reporter attributes the actor to itself",
    )

    # --- Disabling the flag revokes cross-actor attribution ---
    resp = http("DELETE", f"/v1/actors/{svc_t24}/ingest-service", token=admin_token)
    CHECKS.eq(resp.status, 200, "T24 admin disables ingest service")
    CHECKS.eq(
        (resp.json.get("actor_id"), resp.json.get("is_ingest_service")),
        (svc_t24, False),
        "T24 disable response body",
    )
    resp = http("DELETE", f"/v1/actors/{svc_t24}/ingest-service", token=admin_token)
    CHECKS.eq(resp.status, 200, "T24 disabling ingest service is idempotent")
    CHECKS.eq(resp.json.get("is_ingest_service"), False, "T24 re-disable stays false")
    resp = http("GET", "/v1/me", token=svc_token_24)
    CHECKS.eq(
        resp.json.get("is_ingest_service"),
        False,
        "T24 /v1/me shows is_ingest_service false after DELETE",
    )
    tickets_before_delete = psql(
        f"SELECT count(*) FROM tickets WHERE factory_id = '{factory_t24}'"
    )
    resp = http(
        "POST",
        ingest_t24,
        t24_payload(f"uuid:{rid}-t24-sub-after-delete", reporter=rep_a_t24),
        token=svc_token_24,
    )
    assert_error(
        resp,
        403,
        "forbidden",
        "T24 disabled ingest service cannot attribute reporter A",
    )
    CHECKS.eq(
        psql(f"SELECT count(*) FROM tickets WHERE factory_id = '{factory_t24}'"),
        tickets_before_delete,
        "T24 disabled attribution created no ticket",
    )


def main() -> int:
    try:
        run_suite()
    except Exception as exc:
        traceback.print_exc()
        print(f"FAIL: {CHECKS.passed} checks passed before failure: {exc}", flush=True)
        return 1
    print(f"PASS: {CHECKS.passed} checks passed", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
