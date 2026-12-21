#!/usr/bin/env python3
"""Exercise source-grounded review through a distribution with synthetic services."""

import json
from pathlib import Path
import socket
import tempfile
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import proc


REPOSITORY = "11111111-1111-4111-8111-111111111111"
MODEL = "22222222-2222-4222-8222-222222222222"
KEY = "synthetic-review-key"
FAILURE_SECRET = "synthetic-canvas-error-secret"
TOKEN = "integration-token"
MODEL_PATH = "/api/v1/repositories/{}/models/{}".format(REPOSITORY, MODEL)
CONFIG_PATH = "/api/v1/repositories/{}/configuration".format(REPOSITORY)
LANGUAGES_PATH = CONFIG_PATH.rsplit("/", 1)[0] + "/languages"


class Fixture(BaseHTTPRequestHandler):
    def respond(self, status, payload):
        body = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.server.requests.append(("GET", self.path, self.headers.get("x-api-key")))
        if self.path == "/api/tags":
            return self.respond(200, {"models": [{"name": "synthetic-model"}]})
        if self.path == "/api/ps":
            return self.respond(200, {"models": []})
        if self.headers.get("x-api-key") != KEY:
            return self.respond(403, {"error": "invalid synthetic key"})
        if self.path.startswith(MODEL_PATH.rsplit("/", 1)[0] + "?"):
            # The review lists the repository's models to compare activity titles with them.
            return self.respond(200, {"total": 1, "data": [{
                "uuid": MODEL, "modelType": "process",
                "titles": {"lang": {"title": "Order"}},
            }]})
        if self.path == MODEL_PATH + "?projection=ALL":
            return self.respond(200, {
                "uuid": MODEL, "modelType": "process",
                "titles": {"lang": {"title": "Order"}},
            })
        if self.path == MODEL_PATH + "/layers":
            return self.respond(200, [])
        if self.path.startswith(LANGUAGES_PATH + "?"):
            # One language is missing and "Order" is no verb, which the review reports.
            return self.respond(200, {"total": 2, "data": [
                {"uuid": "lang", "name": "Svenska", "defaultLanguage": True},
                {"uuid": "other", "name": "English"}]})
        if self.path == CONFIG_PATH:
            return self.respond(200, {})
        if self.path == MODEL_PATH + "/canvas":
            self.server.canvas_count += 1
            if self.server.fail_canvas is not None and self.server.canvas_count >= self.server.fail_canvas:
                return self.respond(503, {
                    "error": "synthetic canvas unavailable",
                    "secret": FAILURE_SECRET,
                    "key": KEY,
                })
            return self.respond(200, {
                "vertices": [{
                    "uuid": "activity-vertex", "objectType": "activity",
                    "x": 200, "y": 120, "width": 75, "height": 50,
                    "labels": {"lang": {"title": "Registrera order"}},
                }],
                "edges": [],
            })
        self.server.unexpected.append(("GET", self.path))
        return self.respond(404, {"error": "unexpected path"})

    def do_POST(self):
        if self.path != "/api/chat":
            self.server.unexpected.append(("POST", self.path))
            return self.respond(403, {"error": "write forbidden"})
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.planner_requests.append(body)
        return self.respond(200, {"message": {
            "role": "assistant", "content": "",
            "tool_calls": [{"function": {"name": "source_review", "arguments": {"query": ""}}}],
        }})

    def do_PUT(self):
        self.server.unexpected.append(("PUT", self.path))
        self.respond(403, {"error": "write forbidden"})

    def do_DELETE(self):
        self.server.unexpected.append(("DELETE", self.path))
        self.respond(403, {"error": "write forbidden"})

    def do_PATCH(self):
        self.server.unexpected.append(("PATCH", self.path))
        self.respond(403, {"error": "write forbidden"})

    def send_error(self, code, message=None, explain=None):
        self.server.unexpected.append((self.command, self.path))
        super().send_error(code, message, explain)

    def log_message(self, format, *args):
        pass


def request(url, body=None):
    headers = {"Authorization": "Bearer " + TOKEN}
    if body is not None:
        headers["Content-Type"] = "application/json"
        body = json.dumps(body).encode()
    req = urllib.request.Request(url, data=body, headers=headers)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        response = opener.open(req, timeout=15)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        return response.status, json.load(response)


def verify(distribution):
    distribution = Path(distribution).resolve(strict=True)
    agent = proc.agent_path(distribution)
    modelm8 = proc.modelm8_path(distribution)
    fixture = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
    fixture.requests, fixture.planner_requests, fixture.unexpected = [], [], []
    fixture.canvas_count, fixture.fail_canvas = 0, None
    thread = threading.Thread(target=fixture.serve_forever)
    thread.start()
    try:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        base = "http://127.0.0.1:{}".format(port)
        fixture_url = "http://127.0.0.1:{}".format(fixture.server_port)
        extra = {
            "PORT": str(port), "AGENT_TOKEN": TOKEN,
            "MODELM8_TRANSPORT": "bundled", "MODELM8_TIMEOUT_MS": "10000",
            "TWO_C8_BASE_URL": fixture_url, "TWO_C8_API_KEY": KEY,
            "TWO_C8_ALLOW_WRITES": "false", "TWO_C8_ALLOW_DELETES": "false",
            "OLLAMA_BASE_URL": fixture_url, "OLLAMA_MODEL": "synthetic-model",
            "USE_LLM": "true", "SOURCE_GROUNDED": "true",
            "RUST_LOG": "trace,rmcp=trace",
        }
        with tempfile.TemporaryDirectory(prefix="jaine-review-test-") as cwd, \
                tempfile.TemporaryFile(mode="w+") as log:
            env = proc.base_env(cwd, extra)
            process = proc.start([agent], cwd=cwd, env=env, stdout=log, stderr=log)
            try:
                deadline = time.monotonic() + 30
                while True:
                    if process.poll() is not None:
                        raise RuntimeError("Bundled agent exited before becoming ready")
                    try:
                        _, health = request(base + "/health")
                        break
                    except urllib.error.URLError:
                        if time.monotonic() >= deadline:
                            raise RuntimeError("Bundled agent did not become ready")
                        time.sleep(0.1)
                assert health["modelm8ProcessConnected"]
                assert health["modelm8"] == "stdio: {}".format(modelm8)
                body = {
                    "sessionId": "synthetic-review",
                    "message": "Granska den här modellen",
                    "context": {"repositoryId": REPOSITORY, "modelId": MODEL},
                }
                status, result = request(base + "/v1/chat", body)
                assert status == 200 and result["error"] is None, (status, result)
                assert result["toolsUsed"] == ["describe_process", "review_process_model"], result
                reply = result["reply"]
                for evidence in (
                    "activity-missing-input-bo", "activity-missing-output-bo",
                    "activity-missing-performer", "error/methodology", "info/methodology",
                    "warning/translation", "warning/naming",
                    "Registrera order", "activity-vertex", "process-symbol-missing", "Fynd: 3 fel, 2 varningar, 1 information",
                ):
                    assert evidence in reply, (evidence, result)
                # Replies are written for a person, so the identifiers are taken out of them.
                assert REPOSITORY not in reply and MODEL not in reply, result
                assert fixture.canvas_count == 2, fixture.requests
                fixture.fail_canvas = fixture.canvas_count + 2
                status, result = request(base + "/v1/chat", body)
                assert status == 503 and result["reply"] == "", (status, result)
                assert "2c8 API error in review_process_model (HTTP 503, reported)" in result["error"], result
                for sensitive in (KEY, FAILURE_SECRET, "synthetic canvas unavailable", MODEL_PATH):
                    assert sensitive not in json.dumps(result), result
                # modelM8 tries a failing read three times, so the failure has to last through the retries.
                assert fixture.canvas_count == 6, fixture.requests
                fixture.fail_canvas = None
                status, result = request(base + "/v1/chat", body)
                assert status == 200 and "activity-missing-input-bo" in result["reply"], result
                assert result["toolsUsed"] == ["describe_process", "review_process_model"], result
                assert process.poll() is None
                assert len(fixture.planner_requests) == 3
                for plan in fixture.planner_requests:
                    assert plan["model"] == "synthetic-model" and plan["stream"] is False
                    assert any(tool["function"]["name"] == "source_review" for tool in plan["tools"])
                assert not fixture.unexpected, fixture.unexpected
                allowed = {MODEL_PATH + "?projection=ALL", MODEL_PATH + "/canvas",
                           MODEL_PATH + "/layers", CONFIG_PATH}
                backend_requests = [r for r in fixture.requests if r[1] not in ("/api/tags", "/api/ps")]
                assert backend_requests and all(
                    method == "GET" and (path in allowed or path.startswith(LANGUAGES_PATH + "?")
                                      or path.startswith(MODEL_PATH.rsplit("/", 1)[0] + "?")) and key == KEY
                    for method, path, key in backend_requests
                ), backend_requests
                assert proc.stop(process) == 0
                log.seek(0)
                logs = log.read()
                provider_requests = json.dumps(fixture.planner_requests)
                for sensitive in (KEY, FAILURE_SECRET, "synthetic canvas unavailable", MODEL_PATH):
                    assert sensitive not in logs, sensitive
                    assert sensitive not in provider_requests, sensitive
            except Exception:
                log.seek(0)
                print(log.read()[-12000:])
                raise
            finally:
                proc.terminate_or_kill(process)
    finally:
        fixture.shutdown()
        thread.join()
        fixture.server_close()


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("distribution", type=Path)
    verify(parser.parse_args().distribution)
    print("Synthetic source-grounded packaged review passed")
