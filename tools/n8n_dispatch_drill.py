#!/usr/bin/env python3
"""Local n8n notification-dispatcher drill for the FactoryBoy engine.

Run from the repository root against the local Compose stack (with the
``n8nio/n8n:3.7.7`` image available):

    python tools/n8n_dispatch_drill.py

What it does, using synthetic data only:

1. Seeds the local engine API with a synthetic tenant, factory, asset,
   operator actor, and three ``ticket.new`` notification recipients, then
   creates one ticket so the engine enqueues three ``pending`` outbox rows.
2. Starts a stdlib HTTP stub on the host that imitates the WhatsApp Cloud API
   ``POST /{version}/{phone_number_id}/messages`` endpoint and returns three
   different outcomes by recipient: 200 (sent), 500 (retry), 400 (failed
   permanently). It checks the bearer token, path, and template payload shape.
3. Builds a temporary CLI copy of
   ``integrations/n8n/factoryboy-notification-dispatcher.json`` with the
   schedule trigger swapped for an Execute Workflow Trigger, local
   configuration values, and private test credentials, then runs it with the
   n8n 3.7.7 Docker image (``import:workflow``, ``import:credentials``,
   ``execute``).
4. Verifies the execution summary, the captured provider requests, and the
   engine outbox states (``sent``, ``retry_scheduled``, ``failed_permanent``)
   including attempt counts, sanitized errors, and retry backoff.
5. Runs the workflow again immediately and verifies the no-claim path (no
   provider call, no state change), and runs an unedited placeholder copy to
   verify the CONFIG placeholder guard fails before any HTTP call.

No credentials or test files are written inside the repository. The local
Compose stack is only used with synthetic data; never point this at a shared
or non-local environment. Exits 0 on PASS, 1 on any failure.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import uuid
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BASE_URL = os.environ.get("FB_BASE_URL", "http://127.0.0.1:8080").rstrip("/")
BOOTSTRAP_TOKEN = os.environ.get("FB_BOOTSTRAP_TOKEN", "factoryboy-local-bootstrap")
N8N_IMAGE = "n8nio/n8n:3.7.7"
WEBHOOK_PATH = "/v0.0-drill/drill-phone-id/messages"
WA_TOKEN = "synthetic-drill-whatsapp-token"
WORKFLOW_FILE = ROOT / "integrations" / "n8n" / "factoryboy-notification-dispatcher.json"
DRILL_WORKFLOW_ID = "factoryboyNotifyDrill"
PLACEHOLDER_WORKFLOW_ID = "factoryboyNotifyPlaceholder"

PASSED = 0


def ok(condition: bool, message: str) -> None:
    global PASSED
    if not condition:
        raise AssertionError(message)
    PASSED += 1
    print(f"PASS  {message}", flush=True)


def run(args: list[str], cwd: Path | None = None, timeout: float = 120.0) -> subprocess.CompletedProcess:
    return subprocess.run(
        args,
        cwd=str(cwd or ROOT),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )


def docker_n8n(temp_dir: Path, encryption_key: str, args: list[str], timeout: float = 120.0) -> subprocess.CompletedProcess:
    return run(
        [
            "docker",
            "run",
            "--rm",
            "-v",
            f"{temp_dir}:/work",
            "-e",
            "N8N_USER_FOLDER=/work/n8n-data",
            "-e",
            f"N8N_ENCRYPTION_KEY={encryption_key}",
            "-e",
            "N8N_DIAGNOSTICS_ENABLED=false",
            "-e",
            "N8N_BLOCK_ENV_ACCESS_IN_NODE=false",
            "-e",
            "GENERIC_TIMEZONE=UTC",
            N8N_IMAGE,
            *args,
        ],
        cwd=ROOT,
        timeout=timeout,
    )


def api(method: str, path: str, payload=None, token: str | None = None):
    headers = {"Accept": "application/json"}
    data = None
    if payload is not None:
        data = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json"
    if token:
        headers["Authorization"] = f"Bearer {token}"
    request = urllib.request.Request(BASE_URL + path, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=20) as response:
            raw = response.read()
            return response.status, (json.loads(raw) if raw else None)
    except urllib.error.HTTPError as exc:
        raw = exc.read()
        try:
            body = json.loads(raw) if raw else None
        except Exception:
            body = raw.decode("utf-8", "replace")
        return exc.code, body


def utc_stamp(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def parse_n8n_execution(stdout: str, stderr: str) -> dict:
    text = stdout + "\n" + stderr
    start = text.find("{")
    while start != -1:
        try:
            return json.loads(text[start:])
        except Exception:
            start = text.find("{", start + 1)
    raise AssertionError(f"could not parse n8n execution JSON; tail:\n{text[-2000:]}")


def node_items(execution: dict, node_name: str) -> list[dict]:
    run_data = execution.get("data", {}).get("resultData", {}).get("runData", {})
    items = []
    for run_record in run_data.get(node_name, []):
        for output in run_record.get("data", {}).get("main", []) or []:
            for item in output or []:
                items.append(item.get("json", {}))
    return items


class StubState:
    def __init__(self) -> None:
        self.requests: list[dict] = []
        self.lock = threading.Lock()


class WhatsAppStubHandler(BaseHTTPRequestHandler):
    state: StubState

    def _send(self, status: int, body: dict) -> None:
        raw = json.dumps(body).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_POST(self) -> None:  # noqa: N802 - stdlib handler name
        length = int(self.headers.get("Content-Length", "0") or "0")
        raw_body = self.rfile.read(length).decode("utf-8", "replace")
        auth = self.headers.get("Authorization", "")
        entry = {"path": self.path, "auth": auth, "raw": raw_body}
        try:
            entry["body"] = json.loads(raw_body) if raw_body else None
        except Exception:
            entry["body"] = None

        if self.path != WEBHOOK_PATH:
            entry["status"] = 404
            self._record(entry)
            self._send(404, {"error": {"message": "unknown path"}})
            return
        if auth != f"Bearer {WA_TOKEN}":
            entry["status"] = 401
            self._record(entry)
            self._send(401, {"error": {"message": "invalid bearer token"}})
            return
        body = entry.get("body")
        to = body.get("to") if isinstance(body, dict) else ""
        if not isinstance(to, str) or len(to) < 1:
            entry["status"] = 400
            self._record(entry)
            self._send(400, {"error": {"message": "missing recipient"}})
            return

        if to.endswith("1"):
            entry["status"] = 200
            self._record(entry)
            self._send(
                200,
                {
                    "messaging_product": "whatsapp",
                    "contacts": [{"wa_id": to}],
                    "messages": [{"id": f"wamid.synthetic.drill.{to}"}],
                },
            )
        elif to.endswith("2"):
            entry["status"] = 500
            self._record(entry)
            self._send(
                500,
                {
                    "error": {
                        "message": "synthetic provider transient failure",
                        "type": "OAuthException",
                        "code": 500,
                    }
                },
            )
        elif to.endswith("3"):
            entry["status"] = 400
            self._record(entry)
            self._send(
                400,
                {
                    "error": {
                        "message": "synthetic provider invalid recipient",
                        "type": "OAuthException",
                        "code": 131026,
                    }
                },
            )
        else:
            entry["status"] = 200
            self._record(entry)
            self._send(200, {"messages": [{"id": f"wamid.synthetic.drill.{to}"}]})

    def _record(self, entry: dict) -> None:
        with self.state.lock:
            self.state.requests.append(entry)

    def log_message(self, *args) -> None:  # silence stub logging
        return


def build_test_workflow(temp_dir: Path, engine_url: str, stub_port: int, tenant_id: str, factory_id: str) -> None:
    text = WORKFLOW_FILE.read_text(encoding="utf-8")
    replacements = {
        "REPLACE_WITH_ENGINE_BASE_URL": engine_url,
        "REPLACE_WITH_TENANT_UUID": tenant_id,
        "REPLACE_WITH_FACTORY_UUID": factory_id,
        "REPLACE_WITH_WHATSAPP_GRAPH_API_VERSION": "v0.0-drill",
        "REPLACE_WITH_WHATSAPP_PHONE_NUMBER_ID": "drill-phone-id",
        "REPLACE_WITH_WHATSAPP_TEMPLATE_NAME": "factoryboy_drill_alert",
        "REPLACE_WITH_WHATSAPP_TEMPLATE_LANGUAGE": "en_US",
        "whatsapp_api_base_url: 'https://graph.facebook.com'": "whatsapp_api_base_url: 'http://host.docker.internal:"
        + str(stub_port)
        + "'",
    }
    for old, new in replacements.items():
        if old not in text:
            raise AssertionError(f"workflow template is missing expected text: {old}")
        text = text.replace(old, new)
    workflow = json.loads(text)
    workflow["id"] = DRILL_WORKFLOW_ID
    workflow["name"] = "FactoryBoy Notification Dispatcher (drill)"
    trigger = workflow["nodes"][0]
    if trigger["name"] != "Schedule Trigger":
        raise AssertionError("first workflow node is not Schedule Trigger")
    trigger["type"] = "n8n-nodes-base.executeWorkflowTrigger"
    trigger["typeVersion"] = 1.3
    trigger["parameters"] = {"inputSource": "passthrough"}
    (temp_dir / "workflow.json").write_text(
        json.dumps(workflow, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n"
    )

    placeholder = json.loads(WORKFLOW_FILE.read_text(encoding="utf-8"))
    placeholder["id"] = PLACEHOLDER_WORKFLOW_ID
    placeholder["name"] = "FactoryBoy Notification Dispatcher (placeholder guard)"
    trigger = placeholder["nodes"][0]
    trigger["type"] = "n8n-nodes-base.executeWorkflowTrigger"
    trigger["typeVersion"] = 1.3
    trigger["parameters"] = {"inputSource": "passthrough"}
    (temp_dir / "workflow-placeholder.json").write_text(
        json.dumps(placeholder, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n"
    )


def write_credentials(temp_dir: Path, admin_token: str) -> None:
    credentials = [
        {
            "id": "factoryboy-engine-dispatcher",
            "name": "FactoryBoy Engine Dispatcher Token",
            "type": "httpBearerAuth",
            "data": {"token": admin_token},
        },
        {
            "id": "whatsapp-cloud-api-token",
            "name": "WhatsApp Cloud API Token",
            "type": "httpBearerAuth",
            "data": {"token": WA_TOKEN},
        },
    ]
    (temp_dir / "credentials.json").write_text(
        json.dumps(credentials, indent=2) + "\n", encoding="utf-8", newline="\n"
    )


def init_n8n_data(temp_dir: Path, encryption_key: str, rid: str) -> None:
    """Start n8n once so the data directory has an active encryption key.

    A fresh n8n data directory runs migrations for roughly 20-30 seconds before
    the editor becomes ready; ``import:credentials`` fails with "No active
    encryption key found" until that initialization finishes.
    """
    name = f"factoryboy-n8n-drill-init-{rid}"
    started = run(
        [
            "docker",
            "run",
            "-d",
            "--name",
            name,
            "-v",
            f"{temp_dir}:/work",
            "-e",
            "N8N_USER_FOLDER=/work/n8n-data",
            "-e",
            f"N8N_ENCRYPTION_KEY={encryption_key}",
            "-e",
            "N8N_DIAGNOSTICS_ENABLED=false",
            "-e",
            "N8N_BLOCK_ENV_ACCESS_IN_NODE=false",
            N8N_IMAGE,
            "start",
        ],
        timeout=60.0,
    )
    if started.returncode != 0:
        raise AssertionError(f"could not start n8n init container: {started.stderr[-500:]}")
    try:
        deadline = time.time() + 120.0
        ready = False
        while time.time() < deadline:
            logs = run(["docker", "logs", name], timeout=30.0)
            combined = (logs.stdout or "") + "\n" + (logs.stderr or "")
            if "Editor is now accessible" in combined:
                ready = True
                break
            time.sleep(2.0)
        if not ready:
            raise AssertionError("n8n init container did not become ready within 120 seconds")
    finally:
        run(["docker", "stop", name], timeout=60.0)
        run(["docker", "rm", "-f", name], timeout=60.0)


def import_n8n_assets(temp_dir: Path, encryption_key: str) -> None:
    result = docker_n8n(
        temp_dir,
        encryption_key,
        ["import:workflow", "--input=/work/workflow.json"],
    )
    if result.returncode != 0 or "Successfully imported" not in (result.stdout + result.stderr):
        raise AssertionError(f"n8n workflow import failed: {result.stdout[-500:]} {result.stderr[-500:]}")
    result = docker_n8n(
        temp_dir,
        encryption_key,
        ["import:workflow", "--input=/work/workflow-placeholder.json"],
    )
    if result.returncode != 0 or "Successfully imported" not in (result.stdout + result.stderr):
        raise AssertionError(f"n8n placeholder workflow import failed: {result.stderr[-500:]}")
    result = docker_n8n(
        temp_dir,
        encryption_key,
        ["import:credentials", "--input=/work/credentials.json"],
    )
    if result.returncode != 0:
        raise AssertionError(f"n8n credentials import failed: {result.stdout[-500:]} {result.stderr[-500:]}")


def execute_n8n(temp_dir: Path, encryption_key: str, workflow_id: str) -> dict:
    result = docker_n8n(
        temp_dir,
        encryption_key,
        ["execute", f"--id={workflow_id}", "--rawOutput"],
        timeout=180.0,
    )
    execution = parse_n8n_execution(result.stdout, result.stderr)
    return execution


def main() -> int:
    temp_dir = Path(tempfile.mkdtemp(prefix="factoryboy-n8n-dispatch-"))
    keep_temp = "--keep-temp" in sys.argv
    server: ThreadingHTTPServer | None = None
    try:
        # Pre-flight: Docker and the local stack.
        docker_check = run(["docker", "info"], timeout=30.0)
        if docker_check.returncode != 0:
            raise AssertionError("Docker daemon is not reachable")
        image_check = run(["docker", "image", "inspect", N8N_IMAGE], timeout=30.0)
        if image_check.returncode != 0:
            raise AssertionError(
                f"missing Docker image {N8N_IMAGE}; run `docker pull {N8N_IMAGE}` first"
            )
        status, health = api("GET", "/healthz")
        if status != 200:
            raise AssertionError(
                "local Compose stack is not reachable at "
                f"{BASE_URL}; start it with `docker compose up -d --build --wait` first"
            )
        ok(True, "pre-flight: Docker, n8n image, and local engine reachable")

        rid = uuid.uuid4().hex[:8]

        # Seed synthetic engine scope and recipients.
        status, boot = api(
            "POST",
            "/v1/auth/bootstrap",
            {"actor_id": f"drill-admin-{rid}", "display_name": "Dispatch Drill Admin"},
            token=BOOTSTRAP_TOKEN,
        )
        if status != 200 or not isinstance(boot, dict) or "token" not in boot:
            raise AssertionError(f"bootstrap failed: HTTP {status} {boot}")
        admin_token = boot["token"]
        ok(True, "bootstrap synthetic platform admin")

        status, tenant = api("POST", "/v1/tenants", {"name": f"Drill Tenant {rid}"}, token=admin_token)
        ok(status == 201, "create synthetic tenant")
        tenant_id = tenant["id"]

        status, factory = api(
            "POST",
            f"/v1/tenants/{tenant_id}/factories",
            {"name": f"Drill Factory {rid}", "timezone": "Asia/Kolkata", "language": "en"},
            token=admin_token,
        )
        ok(status == 201, "create synthetic factory")
        factory_id = factory["id"]

        status, asset = api(
            "POST",
            f"/v1/tenants/{tenant_id}/factories/{factory_id}/assets",
            {
                "name": f"Drill Pump {rid}",
                "line": "Drill Line 1",
                "location": "Drill Bay 1",
                "criticality": "high",
                "qr_code": f"drill-qr-{rid}",
            },
            token=admin_token,
        )
        ok(status == 201, "create synthetic asset")
        asset_id = asset["id"]

        operator_id = f"drill-op-{rid}"
        status, operator = api("POST", "/v1/actors", {"actor_id": operator_id}, token=admin_token)
        ok(status in (200, 201) and "token" in operator, "create synthetic operator actor")
        operator_token = operator["token"]
        status, _ = api(
            "POST",
            f"/v1/tenants/{tenant_id}/factories/{factory_id}/memberships",
            {"actor_id": operator_id, "role": "operator_reporter"},
            token=admin_token,
        )
        ok(status == 200, "assign operator_reporter membership")

        recipients = [
            ("+919900000001", "Drill OK"),
            ("+919900000002", "Drill Retry"),
            ("+919900000003", "Drill Permanent"),
        ]
        for destination, display_name in recipients:
            status, _ = api(
                "POST",
                f"/v1/tenants/{tenant_id}/factories/{factory_id}/notifications/recipients",
                {"purpose": "ticket.new", "destination": destination, "display_name": display_name},
                token=admin_token,
            )
            if status != 201:
                raise AssertionError(f"recipient create failed for {destination}: HTTP {status}")
        ok(True, "configure three ticket.new recipients")

        occurred_at = utc_stamp(datetime.now(timezone.utc) - timedelta(seconds=2))
        event_id = f"drill-{rid}-create"
        status, created = api(
            "POST",
            f"/v1/tenants/{tenant_id}/factories/{factory_id}/tickets",
            {"event_id": event_id, "asset_id": asset_id, "occurred_at": occurred_at},
            token=operator_token,
        )
        ok(status == 201, "create ticket (enqueues three pending notifications)")
        ticket_id = created["ticket"]["id"]

        notifications_path = f"/v1/tenants/{tenant_id}/factories/{factory_id}/notifications?limit=100"
        status, listed = api("GET", notifications_path, token=admin_token)
        ok(status == 200 and len(listed.get("notifications", [])) == 3, "three pending outbox rows visible")
        ok(
            all(row.get("state") == "pending" and row.get("attempt_count") == 0 for row in listed["notifications"]),
            "outbox rows start pending with zero attempts",
        )

        # Start local WhatsApp stub.
        stub_state = StubState()

        class Handler(WhatsAppStubHandler):
            state = stub_state

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        stub_port = server.server_address[1]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        ok(True, f"WhatsApp stub listening on loopback port {stub_port}")

        # Prepare n8n workflow copy and credentials.
        engine_url = os.environ.get("FB_DRILL_ENGINE_URL", "http://host.docker.internal:8080").rstrip("/")
        build_test_workflow(temp_dir, engine_url, stub_port, tenant_id, factory_id)
        write_credentials(temp_dir, admin_token)
        encryption_key = uuid.uuid4().hex
        init_n8n_data(temp_dir, encryption_key, rid)
        import_n8n_assets(temp_dir, encryption_key)
        ok(True, "n8n data initialized; workflow and test credentials imported privately")

        # Run 1: claim, send three provider requests, record three outcomes.
        execution = execute_n8n(temp_dir, encryption_key, DRILL_WORKFLOW_ID)
        ok(execution.get("status") == "success", "run 1 execution status success")
        summary_items = node_items(execution, "Summarize")
        ok(len(summary_items) == 3, "run 1 summarized three dispatched notifications")
        ok(all(item.get("outcome_recorded") is True for item in summary_items), "all three outcomes recorded")
        results = sorted(item.get("result") for item in summary_items)
        ok(results == ["failed_permanent", "retry", "sent"], "classified outcomes are sent, retry, failed_permanent")
        sent_items = [item for item in summary_items if item["result"] == "sent"]
        ok(
            len(sent_items) == 1
            and sent_items[0].get("http_status") == 200
            and isinstance(sent_items[0].get("provider_message_id"), str)
            and sent_items[0]["provider_message_id"].startswith("wamid.synthetic.drill."),
            "sent item captured provider message id",
        )
        statuses = sorted(item.get("http_status") for item in summary_items)
        ok(statuses == [200, 400, 500], "provider HTTP statuses were 200, 400, and 500")
        ok(
            all(item.get("outcome_status") == 200 for item in summary_items),
            "every outcome endpoint call returned 200",
        )

        with stub_state.lock:
            requests = list(stub_state.requests)
        ok(len(requests) == 3, "stub received exactly three WhatsApp message requests")
        ok(all(entry["path"] == WEBHOOK_PATH for entry in requests), "all requests used the expected Graph messages path")
        ok(all(entry["auth"] == f"Bearer {WA_TOKEN}" for entry in requests), "all requests used the configured bearer credential")
        expected_tos = {"919900000001", "919900000002", "919900000003"}
        ok({entry["body"].get("to") for entry in requests} == expected_tos, "recipient numbers were digit-normalized")
        for entry in requests:
            body = entry["body"]
            template = body.get("template", {})
            components = template.get("components", [])
            parameters = components[0].get("parameters", []) if components else []
            parameter_text = parameters[0].get("text", "") if parameters else ""
            ok(
                body.get("messaging_product") == "whatsapp"
                and body.get("type") == "template"
                and template.get("name") == "factoryboy_drill_alert"
                and template.get("language", {}).get("code") == "en_US"
                and len(components) == 1
                and components[0].get("type") == "body"
                and len(parameters) == 1
                and parameters[0].get("type") == "text"
                and ticket_id in parameter_text
                and "\n" not in parameter_text
                and "\t" not in parameter_text
                and "    " not in parameter_text,
                f"WhatsApp template payload valid for to={body.get('to')}",
            )

        status, listed = api("GET", notifications_path, token=admin_token)
        rows = {row["recipient"]: row for row in listed.get("notifications", [])}
        ok(status == 200 and len(rows) == 3, "three outbox rows after dispatch")
        ok(
            rows["+919900000001"]["state"] == "sent"
            and rows["+919900000001"]["attempt_count"] == 1
            and rows["+919900000001"]["last_error"] is None,
            "successful recipient row is sent with cleared error",
        )
        ok(
            rows["+919900000002"]["state"] == "retry_scheduled"
            and rows["+919900000002"]["attempt_count"] == 1
            and "HTTP 500" in (rows["+919900000002"]["last_error"] or "")
            and "synthetic provider transient failure" in (rows["+919900000002"]["last_error"] or ""),
            "provider 500 row is retry_scheduled with sanitized error",
        )
        ok(
            rows["+919900000003"]["state"] == "failed_permanent"
            and rows["+919900000003"]["attempt_count"] == 1
            and "HTTP 400" in (rows["+919900000003"]["last_error"] or "")
            and "synthetic provider invalid recipient" in (rows["+919900000003"]["last_error"] or ""),
            "provider 400 row is failed_permanent with sanitized error",
        )
        retry_next = rows["+919900000002"]["next_attempt_at"]
        if not isinstance(retry_next, str):
            raise AssertionError(f"retry row lacks next_attempt_at: {rows['+919900000002']}")
        retry_at = datetime.fromisoformat(retry_next.replace("Z", "+00:00"))
        now = datetime.now(timezone.utc)
        ok(
            timedelta(seconds=40) <= retry_at - now <= timedelta(seconds=90),
            "retry row scheduled about 60 seconds ahead",
        )
        ok(
            all(len(row.get("last_error") or "") <= 500 for row in rows.values()),
            "last_error values stay within 500 characters",
        )

        # Run 2: immediately rerun; nothing is claimable (retry backoff not elapsed).
        execution2 = execute_n8n(temp_dir, encryption_key, DRILL_WORKFLOW_ID)
        ok(execution2.get("status") == "success", "run 2 (no claimable rows) execution status success")
        ok(execution2.get("data", {}).get("resultData", {}).get("lastNodeExecuted") == "Prepare Messages", "run 2 stopped at Prepare Messages with zero items")
        with stub_state.lock:
            request_count_after = len(stub_state.requests)
        ok(request_count_after == 3, "run 2 sent no additional provider requests")
        status, listed2 = api("GET", notifications_path, token=admin_token)
        rows2 = {row["recipient"]: row for row in listed2.get("notifications", [])}
        ok(
            all(rows2[number]["state"] == rows[number]["state"] and rows2[number]["attempt_count"] == 1 for number in rows),
            "run 2 changed no outbox state and added no attempts",
        )

        # Placeholder guard: unedited workflow fails before any HTTP request.
        placeholder_result = docker_n8n(
            temp_dir,
            encryption_key,
            ["execute", f"--id={PLACEHOLDER_WORKFLOW_ID}", "--rawOutput"],
            timeout=180.0,
        )
        placeholder_error = (placeholder_result.stdout or "") + "\n" + (placeholder_result.stderr or "")
        ok(
            "Edit CONFIG in the Build Config node" in placeholder_error
            and "engine_base_url" in placeholder_error
            and "whatsapp_template_name" in placeholder_error,
            "placeholder guard names missing CONFIG keys at Build Config",
        )
        with stub_state.lock:
            ok(len(stub_state.requests) == 3, "placeholder copy made no provider requests")
        status, listed3 = api("GET", notifications_path, token=admin_token)
        ok(len(listed3.get("notifications", [])) == 3, "placeholder copy claimed no new rows")

    except Exception as exc:
        print(f"FAIL: {PASSED} checks passed before failure: {exc}", flush=True)
        return 1
    finally:
        if server is not None:
            server.shutdown()
            server.server_close()
        if keep_temp:
            print(f"Kept temporary files at {temp_dir}", flush=True)
        else:
            shutil.rmtree(temp_dir, ignore_errors=True)

    print(f"Result: PASS (n8n notification dispatcher drill; {PASSED} checks)", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
