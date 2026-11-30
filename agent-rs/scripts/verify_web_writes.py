#!/usr/bin/env python3
"""Check controlled writes through `jaine-agent web` in a built macOS distribution.

The packaged modelM8 talks to a synthetic 2c8 backend and a scripted Ollama double
proposes the tool calls, so the test never reaches a real service.
"""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shutil
import threading
import time
import urllib.error
import urllib.request

from verify_distribution import web_agent


REPOSITORY = "11111111-1111-4111-8111-111111111111"
MODEL = "44444444-4444-4444-8444-444444444444"
DESCRIPTION_TYPE = "55555555-5555-4555-8555-555555555555"
KEY = "synthetic-write-key"
REPOSITORY_PATH = "/mt-backend/api/v1/repositories/" + REPOSITORY
WRITE_PATH = "{}/models/{}/descriptions/{}".format(REPOSITORY_PATH, MODEL, DESCRIPTION_TYPE)
WRITE_TOOL = "update_model_description"
PAYLOAD = {"text": "synthetic authorised description"}


class Services(ThreadingHTTPServer):
    """One loopback server acting as both the 2c8 backend and Ollama."""

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.writes = []
        self.offered_tools = set()
        self.tool_results = []


class Handler(BaseHTTPRequestHandler):
    def reply(self, payload, status=200):
        data = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        return json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"null")

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/api/tags":
            self.reply({"models": [{"name": "scripted-model"}]})
        elif self.headers.get("x-api-key") != KEY:
            self.reply({}, 403)
        elif path == "/mt-backend/api/v1/repositories":
            self.reply([{"uuid": REPOSITORY, "name": "Test Repo"}])
        elif path == REPOSITORY_PATH:
            self.reply({"uuid": REPOSITORY, "name": "Test Repo"})
        else:
            self.reply({}, 404)

    def do_PATCH(self):
        self.server.writes.append((self.path, self.body()))
        self.reply({"ok": True}, 200 if self.headers.get("x-api-key") == KEY else 403)

    def do_POST(self):
        if self.path != "/api/chat":
            self.server.writes.append((self.path, self.body()))
            self.reply({}, 404)
            return
        request = self.body()
        self.server.offered_tools = {tool["function"]["name"] for tool in request["tools"]}
        results = [m["content"] for m in request["messages"] if m["role"] == "tool"]
        self.server.tool_results = results
        calls = [
            ("lock_write_repository", {"repositoryId": REPOSITORY}),
            (WRITE_TOOL, {"repositoryId": REPOSITORY, "modelId": MODEL,
                          "descriptionTypeId": DESCRIPTION_TYPE, "body": PAYLOAD}),
        ]
        if len(results) < len(calls):
            name, arguments = calls[len(results)]
            message = {"role": "assistant", "content": "", "tool_calls": [
                {"function": {"name": name, "arguments": arguments}}]}
        else:
            message = {"role": "assistant", "content": "Klart"}
        self.reply({"message": message})

    def log_message(self, format, *args):
        pass


def request_json(base, token, path, body=None):
    headers = {"Authorization": "Bearer " + token, "Origin": base}
    if body is not None:
        headers["Content-Type"] = "application/json"
        body = json.dumps(body).encode()
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(urllib.request.Request(base + path, body, headers), timeout=30) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        return error.code, json.load(error)


def run_scenario(agent, directory, allow_writes, deny_repository=False):
    """Run one chat that tries to lock the repository and write to it."""
    services = Services()
    thread = threading.Thread(target=services.serve_forever)
    thread.start()
    try:
        address = "http://127.0.0.1:{}".format(services.server_port)
        env = {"OLLAMA_BASE_URL": address}
        if deny_repository:
            env["TWO_C8_WRITE_DENY_REPOSITORY_IDS"] = REPOSITORY
        with web_agent(agent, directory, env) as (base, token, _):
            status, started = request_json(base, token, "/simple/connect", {
                "baseUrl": address + "/mt-backend", "apiKey": KEY, "allowWrites": allow_writes})
            if status != 202:
                raise RuntimeError("Web connect failed: {} {}".format(status, started))
            deadline = time.monotonic() + 30
            while not request_json(base, token, "/health")[1].get("modelm8ProcessConnected"):
                if time.monotonic() >= deadline:
                    raise RuntimeError("modelM8 did not start")
                time.sleep(0.1)
            status, repositories = request_json(base, token, "/simple/repositories")
            if status != 200 or repositories.get("writesAllowed") is not allow_writes:
                raise RuntimeError("Unexpected repository reply: {}".format(repositories))
            status, session = request_json(base, token, "/v1/sessions", {
                "repositoryId": REPOSITORY, "model": "scripted-model",
                "authMode": "server", "provider": "ollama"})
            if status != 201:
                raise RuntimeError("Session failed: {} {}".format(status, session))
            status, reply = request_json(base, token, "/v1/chat", {
                "sessionId": session["sessionId"], "message": "Uppdatera beskrivningen",
                "context": {"repositoryId": REPOSITORY}, "expectedProvider": "ollama"})
        return services, status, reply
    finally:
        services.shutdown()
        thread.join()
        services.server_close()


def verify(distribution):
    # modelM8 gets only this path, so its start proves the bundled runtime is used.
    if shutil.which("node", path="/usr/bin:/bin"):
        raise RuntimeError("Node.js on the system path hides a missing bundled runtime")
    distribution = Path(distribution).resolve(strict=True)
    agent = distribution / "bin" / "jaine-agent"

    services, status, reply = run_scenario(agent, distribution.parent, allow_writes=False)
    if WRITE_TOOL in services.offered_tools or services.writes or not reply.get("error"):
        raise RuntimeError("Writes must be unavailable when unchecked: {} {}".format(status, reply))

    services, status, reply = run_scenario(agent, distribution.parent, allow_writes=True)
    if status != 200 or reply.get("reply") != "Klart" or services.writes != [(WRITE_PATH, PAYLOAD)]:
        raise RuntimeError("Controlled write failed: {} {} {}".format(
            reply, services.writes, services.tool_results))

    services, status, reply = run_scenario(
        agent, distribution.parent, allow_writes=True, deny_repository=True)
    # JAIne removes modelM8's error details; the otherwise identical run above succeeds.
    if services.writes or "write blocked" not in services.tool_results[-1]:
        raise RuntimeError("The operator deny list must block writes: {} {} {}".format(
            reply, services.writes, services.tool_results))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("distribution", type=Path)
    verify(parser.parse_args().distribution)
    print("Controlled web write test passed")


if __name__ == "__main__":
    main()
