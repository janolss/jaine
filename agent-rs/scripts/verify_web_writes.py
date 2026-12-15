#!/usr/bin/env python3
"""Check controlled writes through `jaine-agent web` in a built macOS or Windows distribution.

The packaged modelM8 talks to a synthetic 2c8 backend and a scripted Ollama double
proposes the tool calls, so the test never reaches a real service.
"""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import re
import shutil
import threading
import time
import urllib.error
import urllib.request

import proc
from verify_distribution import web_agent


REPOSITORY = "11111111-1111-4111-8111-111111111111"
MODEL = "44444444-4444-4444-8444-444444444444"
DESCRIPTION_TYPE = "55555555-5555-4555-8555-555555555555"
KEY = "synthetic-write-key"
REPOSITORY_PATH = "/mt-backend/api/v1/repositories/" + REPOSITORY
WRITE_PATH = "{}/models/{}/descriptions/{}".format(REPOSITORY_PATH, MODEL, DESCRIPTION_TYPE)
WRITE_TOOL = "update_model_description"
PAYLOAD = {"content": "synthetic authorised description"}
CALLS = ["lock_write_repository", WRITE_TOOL]
# The packaged catalog tools that must ask the user. A new modelM8 tool has to be
# added here or to READ_ONLY_TOOL_NAMES, so a lock update cannot skip the review.
CONFIRMED_TOOLS = {
    "add_process_step", "apply_model_proposal", "check_relation_script", "confirm_translations",
    "create_breakdown", "create_canvas_edge", "create_description_type", "create_document_root",
    "create_document_type", "create_layer", "create_model_context", "create_model_version",
    "create_process_map", "create_process_model", "create_relation", "create_repository",
    "create_symbol",
    "delete_breakdown", "delete_canvas_edge", "delete_canvas_vertex", "delete_description_type",
    "delete_document_root", "delete_document_type", "delete_layer", "delete_matrix",
    "delete_model", "delete_model_context", "delete_mt_document", "delete_relation",
    "delete_symbol", "execute_relation", "link_breakdown", "link_document",
    "link_documents_to_exclusive_model_symbol",
    "lock_write_repository", "merge_duplicate_documents", "merge_duplicate_objects",
    "move_canvas_vertices", "place_in_swimlane",
    "retarget_vertex_symbol", "reuse_symbol", "run_ims_document_smoke",
    "set_activity_controls", "set_activity_performer",
    "set_activity_used_by", "set_step_io", "unlink_document", "unlock_write_repository",
    "update_canvas_edges", "update_description_type", "update_document_root",
    "update_document_type", "update_model_context", "update_model_description",
    "update_model_version", "update_relation", "update_repository", "update_swimlane_settings",
    "update_symbol_description", "update_titles",
}


class Services(ThreadingHTTPServer):
    """One loopback server acting as both the 2c8 backend and Ollama."""

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.writes = []
        self.offered_tools = set()
        self.instructions = ""
        self.question = ""
        self.catalogue = ""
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
        # Ollama is asked about the model's context; that is no write to 2c8.
        if self.path == "/api/show":
            self.body()
            self.reply({})
            return
        if self.path != "/api/chat":
            self.server.writes.append((self.path, self.body()))
            self.reply({}, 404)
            return
        request = self.body()
        self.server.offered_tools = {tool["function"]["name"] for tool in request["tools"]}
        self.server.instructions = request["messages"][0]["content"]
        self.server.question = [m["content"] for m in request["messages"] if m["role"] == "user"][-1]
        self.server.catalogue = json.dumps(request["tools"])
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
        self.reply({"message": message, "done": True})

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


def stop_at_question(base, token, services, session_id, reply):
    """Stop instead of answering; a later approval must not revive the call."""
    approval = reply.get("approval") or {}
    status, stopping = request_json(base, token, "/v1/chat/stop", {"sessionId": session_id})
    if status != 202:
        raise RuntimeError("Stop failed: {} {}".format(status, stopping))
    status, reply = request_json(base, token, "/v1/approvals/" + approval["id"], {
        "sessionId": session_id, "approve": True})
    if status != 200 or reply.get("reply") != "Svaret avbröts." or services.writes:
        raise RuntimeError("A stopped turn must not write: {} {}".format(reply, services.writes))
    return [approval["tool"]], reply


def answer_questions(base, token, services, session_id, reply, answers):
    """Answer each confirmation; nothing may be written before its approval.

    An answer is True, False or "session" for the rest of the chat.
    """
    asked = []
    while reply.get("approval"):
        approval = reply["approval"]
        tool = approval["tool"]
        asked.append(tool)
        if services.writes:
            raise RuntimeError("A write happened before approval: {}".format(services.writes))
        if tool == WRITE_TOOL and approval["arguments"].get("body") != PAYLOAD:
            raise RuntimeError("The question must show the arguments: {}".format(approval))
        path = "/v1/approvals/" + approval["id"]
        status, rejected = request_json(base, token, path, {
            "sessionId": "another-session", "approve": True})
        if status != 404 or services.writes:
            raise RuntimeError("Another session answered: {} {}".format(status, rejected))
        answer = {"sessionId": session_id, "approve": bool(answers[tool])}
        if answers[tool] == "session":
            if approval.get("sessionApprovable") is not True:
                raise RuntimeError("The call cannot be approved for the session: {}".format(approval))
            answer["forSession"] = True
        status, reply = request_json(base, token, path, answer)
        if status != 200:
            raise RuntimeError("Answer failed: {} {}".format(status, reply))
        if request_json(base, token, path, {"sessionId": session_id, "approve": True})[0] != 404:
            raise RuntimeError("A question was answered twice")
    return asked, reply


def revoke_session_approval(base, token, session_id):
    state = "/v1/session/approval?sessionId=" + session_id
    before = request_json(base, token, state)[1]
    revoked = request_json(base, token, "/v1/session/approval/revoke", {"sessionId": session_id})[1]
    after = request_json(base, token, state)[1]
    if (before.get("active"), revoked.get("revoked"), after.get("active")) != (True, True, False):
        raise RuntimeError("The approval must be revocable: {} {} {}".format(before, revoked, after))


def read_journal(path):
    if not path.is_file():
        return []
    # Windows has no permission bits; the private directory is the protection there.
    if not proc.WINDOWS and path.stat().st_mode & 0o777 != 0o600:
        raise RuntimeError("The approval journal must be private")
    text = path.read_text("utf-8")
    if KEY in text or PAYLOAD["content"] in text:
        raise RuntimeError("The approval journal must not hold keys or argument content")
    return [json.loads(line) for line in text.splitlines()]


def run_scenario(agent, directory, allow_writes, deny_repository=False, answers=None,
                 block_journal=False, stop=False):
    """Run one chat that tries to lock the repository and write to it.

    `answers` maps tool names to the user's decision. Without it the client does
    not support confirmations.
    """
    services = Services()
    thread = threading.Thread(target=services.serve_forever)
    thread.start()
    try:
        address = "http://127.0.0.1:{}".format(services.server_port)
        env = {"OLLAMA_BASE_URL": address}
        if deny_repository:
            env["TWO_C8_WRITE_DENY_REPOSITORY_IDS"] = REPOSITORY
        with web_agent(agent, directory, env) as (base, token, home):
            journal = proc.data_dir(home) / "approvals.jsonl"
            if block_journal:
                journal.mkdir()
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
            message = {
                "sessionId": session["sessionId"], "message": "Uppdatera beskrivningen",
                "context": {"repositoryId": REPOSITORY}, "expectedProvider": "ollama"}
            if answers is not None or stop:
                message["interactiveApproval"] = True
            status, reply = request_json(base, token, "/v1/chat", message)
            asked = []
            if stop:
                asked, reply = stop_at_question(
                    base, token, services, session["sessionId"], reply)
            elif answers is not None and status == 200:
                asked, reply = answer_questions(
                    base, token, services, session["sessionId"], reply, answers)
            if answers is not None and "session" in answers.values():
                revoke_session_approval(base, token, session["sessionId"])
            services.asked = asked
            services.journal = read_journal(journal)
        return services, status, reply
    finally:
        services.shutdown()
        thread.join()
        services.server_close()


def verify(distribution):
    # modelM8 gets only this path, so its start proves the bundled runtime is used.
    if shutil.which("node", path=proc.base_env(Path.cwd())["PATH"]):
        raise RuntimeError("Node.js on the system path hides a missing bundled runtime")
    distribution = Path(distribution).resolve(strict=True)
    agent = proc.agent_path(distribution)

    services, status, reply = run_scenario(agent, distribution.parent, allow_writes=False)
    if WRITE_TOOL in services.offered_tools or services.writes or not reply.get("error"):
        raise RuntimeError("Writes must be unavailable when unchecked: {} {}".format(status, reply))

    approve_all = {tool: True for tool in CALLS}
    services, status, reply = run_scenario(agent, distribution.parent, allow_writes=True)
    if status != 200 or reply.get("reply") != "Klart" or services.writes:
        raise RuntimeError("A client without confirmations must not write: {} {}".format(
            reply, services.writes))
    verify_tool_policy(services.offered_tools)
    # The real modelM8 write scope reaches the model, and schema boilerplate does not.
    if "the write lock is not set" not in services.question:
        raise RuntimeError("The write scope must be stated: {}".format(services.question))
    if "the write lock is not set" in services.instructions:
        raise RuntimeError("The instructions must not change with the write scope")
    if '"$schema"' in services.catalogue or "[0-9a-fA-F]{8}" in services.catalogue:
        raise RuntimeError("The tool catalogue was not compacted")

    services, status, reply = run_scenario(
        agent, distribution.parent, allow_writes=True, answers=approve_all)
    if (status != 200 or reply.get("reply") != "Klart" or services.asked != CALLS
            or services.writes != [(WRITE_PATH, PAYLOAD)]
            or [item["decision"] for item in reply.get("approvals", [])] != ["approved"] * 2):
        raise RuntimeError("Approved write failed: {} {} {}".format(
            reply, services.writes, services.tool_results))
    recorded = [(item["event"], item.get("tool"), item.get("decision", item.get("outcome")))
                for item in services.journal]
    expected = [entry for tool in CALLS
                for entry in (("decision", tool, "approved"), ("result", None, "ok"))]
    written = services.journal[2] if len(services.journal) == 4 else {}
    if recorded != expected or written.get("targets", {}).get("modelId") != [MODEL]:
        raise RuntimeError("Decisions must be recorded: {}".format(services.journal))

    services, status, reply = run_scenario(
        agent, distribution.parent, allow_writes=True,
        answers={"lock_write_repository": "session"})
    silent = [item.get("bySession", False) for item in reply.get("approvals", [])]
    recorded = [item.get("sessionApproval", item["event"]) for item in services.journal]
    if (reply.get("reply") != "Klart" or services.asked != CALLS[:1]
            or services.writes != [(WRITE_PATH, PAYLOAD)] or silent != [False, True]
            or recorded != ["granted", "result", "used", "result", "sessionApprovalRevoked"]):
        raise RuntimeError("Approval for the session failed: {} {} {}".format(
            reply, services.writes, services.journal))

    services, status, reply = run_scenario(
        agent, distribution.parent, allow_writes=True, answers=approve_all, block_journal=True)
    if (services.writes or reply.get("reply") != "Klart"
            or {item["decision"] for item in reply.get("approvals", [])} != {"notRecorded"}):
        raise RuntimeError("An unrecorded approval must not write: {} {}".format(
            reply, services.writes))

    services, status, reply = run_scenario(
        agent, distribution.parent, allow_writes=True,
        answers={"lock_write_repository": True, WRITE_TOOL: False})
    if (reply.get("reply") != "Klart" or services.asked != CALLS or services.writes
            or [item["decision"] for item in reply.get("approvals", [])]
            != ["approved", "denied"]):
        raise RuntimeError("A denied write must not happen: {} {}".format(reply, services.writes))

    services, status, reply = run_scenario(
        agent, distribution.parent, allow_writes=True, stop=True)
    if (services.writes or services.asked != CALLS[:1]
            or [item.get("decision") for item in services.journal] != ["denied"]):
        raise RuntimeError("Stopping must end the turn: {} {}".format(reply, services.journal))

    services, status, reply = run_scenario(
        agent, distribution.parent, allow_writes=True, deny_repository=True, answers=approve_all)
    outcomes = [item["outcome"] for item in services.journal if item["event"] == "result"]
    if outcomes[-1:] != ["notExecuted"]:
        raise RuntimeError("A blocked write must be recorded as not executed: {}".format(
            services.journal))
    # JAIne removes modelM8's error details; the otherwise identical run above succeeds.
    if services.writes or "write blocked" not in services.tool_results[-1]:
        raise RuntimeError("The operator deny list must block writes: {} {} {}".format(
            reply, services.writes, services.tool_results))


# Classified ahead of the lock: in the next modelM8 release, not in the pinned one.
UPCOMING_TOOLS = {"find_duplicate_objects", "merge_duplicate_documents", "merge_duplicate_objects"}


def verify_tool_policy(offered):
    source = (Path(__file__).resolve().parent.parent / "src" / "tools.rs").read_text("utf-8")
    listed = re.search(r"READ_ONLY_TOOL_NAMES: &\[&str\] = &\[(.*?)\];", source, re.DOTALL)
    reading = set(re.findall(r'"([a-z0-9_]+)"', listed.group(1)))
    # A tool that is classified here but not yet in the package may be missing from it.
    classified = (reading | CONFIRMED_TOOLS) - (UPCOMING_TOOLS - offered)
    if reading & CONFIRMED_TOOLS or offered != classified:
        raise RuntimeError(
            "Classify the packaged modelM8 tools. Unclassified: {}. Missing: {}. Both: {}".format(
                sorted(offered - classified),
                sorted(classified - offered),
                sorted(reading & CONFIRMED_TOOLS)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("distribution", type=Path)
    verify(parser.parse_args().distribution)
    print("Controlled web write test passed")


if __name__ == "__main__":
    main()
