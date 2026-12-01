#!/usr/bin/python3
import json
import os
import subprocess
import sys
import time

if sys.argv[1:] == ["login", "--web-flow"]:
    sys.exit(0)


def send(value):
    body = json.dumps(value).encode()
    sys.stdout.buffer.write(b"Content-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body)
    sys.stdout.buffer.flush()


receipt = [{"environment_keys": sorted(os.environ), "arguments": sys.argv[1:], "pid": os.getpid(),
            "fixture_user_home": os.environ.get("HOME") == os.path.join(os.environ.get("COPILOT_HOME", ""), "test-home"),
            "fixture_runtime_home": os.environ.get("HOME") == os.environ.get("COPILOT_HOME") == os.getcwd(),
            "fixture_pat_a": os.environ.get("COPILOT_SDK_AUTH_TOKEN") == "fixture-pat-a",
            "fixture_pat_b": os.environ.get("COPILOT_SDK_AUTH_TOKEN") == "fixture-pat-b"}]
while True:
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            sys.exit(0)
        if line == b"\r\n":
            break
        key, value = line.decode().split(":", 1)
        headers[key.lower()] = value.strip()
    request = json.loads(sys.stdin.buffer.read(int(headers["content-length"])))
    method = request["method"]
    params = request.get("params", {})
    receipt.append(request)
    with open(os.path.join(os.getcwd(), "..", "receipt.json"), "w") as out:
        json.dump(receipt, out)
    if method == "connect":
        result = {"ok": True, "protocolVersion": 4, "version": "fixture"}
    elif method == "auth.getStatus":
        result = {"isAuthenticated": True}
    elif method == "models.list":
        if os.path.exists(os.path.join(os.getcwd(), "..", "model-list-failure")):
            send({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32000, "message": "synthetic catalog failure"}})
            continue
        result = {"models": [
            {"id": "fixture-model-id", "name": "Fixture Model",
             "capabilities": {"limits": {"max_context_window_tokens": 32000}, "supports": {"vision": True}},
             "billing": {"multiplier": 1.5, "tokenPrices": {"batchSize": 1000, "inputPrice": 2.5}},
             "metadata": {"fixtureDetail": {"value": "synthetic"}},
             "vendor": "Fixture Vendor"},
            {"id": "disabled-model", "name": "Disabled", "capabilities": {}, "policy": {"state": "disabled"}},
            {"id": "", "name": "Invalid", "capabilities": {}}
        ]}
    elif method == "session.create":
        system = params.get("systemMessage", {}).get("content", "")
        session = params["sessionId"]
        result = {"sessionId": session, "workspacePath": os.getcwd()}
    elif method == "session.options.update":
        result = {"success": True}
    elif method == "session.history.importConversation":
        result = {}
    elif method == "session.detach":
        result = {"success": not os.path.exists(os.path.join(os.getcwd(), "..", "detach-failure"))}
    elif method == "session.delete":
        result = {"success": True}
    elif method == "session.sendAndWait":
        if params["prompt"] in ("cleanup-abort", "cleanup-normal"):
            with open("synthetic-pat-marker", "w") as out:
                out.write(os.environ.get("COPILOT_SDK_AUTH_TOKEN", ""))
            helper = subprocess.Popen(
                [sys.executable, "-c", "import time; time.sleep(60)"],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            receipt.append({"helper_pid": helper.pid})
            with open(os.path.join(os.getcwd(), "..", "receipt.json"), "w") as out:
                json.dump(receipt, out)
            if params["prompt"] == "cleanup-abort":
                time.sleep(60)
        if params["prompt"] == "slow":
            time.sleep(1)
        if params["prompt"] == "timeout":
            time.sleep(60)
        if params["prompt"] == "synthetic exhausted account":
            send({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32603,
                "message": "You have exceeded your monthly quota (Request ID: synthetic-request)"}})
            continue
        if params["prompt"] == "failure":
            send({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32000, "message": "synthetic-secret-error"}})
            continue
        content = "fixture-pat-a" if params["prompt"] == "fixture-reflect-token" else "synthetic answer"
        if params["prompt"].startswith("Answer according to the instructions in the system message."):
            envelope = json.loads(params["prompt"].split("\nJSON data: ", 1)[1])
            envelope["tools"] = [] if "No tools are available" in system else ["listed"]
            messages = envelope["messages"]
            user_index = max(i for i, message in enumerate(messages) if message["role"] == "user")
            query = messages[user_index]["content"].split("[/JAIne]\n\n", 1)[-1]
            results = [message for message in messages[user_index + 1:] if message["role"] == "tool"]
            if query == "synthetic planner timeout":
                time.sleep(60)
            if query == "synthetic planner failure":
                send({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32000, "message": "synthetic-private-sdk-error"}})
                continue
            if query == "synthetic quota":
                send({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32603,
                    "message": "You have exceeded your monthly quota (Request ID: synthetic-request)"}})
                continue
            if not envelope["tools"]:
                assert "<selected_local_project_source>" in query
                content = json.dumps({"role": "assistant", "content": "synthetic source answer", "tool_calls": []})
            elif query == "synthetic malformed plan":
                content = "not json"
            elif query == "synthetic response secret":
                content = '{"role":"assistant","content":"synthetic-token","tool_calls":[]}'
            elif query == "synthetic forbidden plan":
                content = json.dumps({"role": "assistant", "content": "", "tool_calls": [
                    {"function": {"name": "unknown_tool", "arguments": {}}}]})
            elif query == "synthetic fenced plan":
                content = "```json\n" + json.dumps({"role": "assistant", "content": None if not results else results[-1]["content"],
                    "tool_calls": [] if results else [{"function": {"name": "list_repositories", "arguments": {}}}]}) + "\n```"
            elif query == "synthetic repaired plan" and "Your previous answer could not be used" not in params["prompt"]:
                content = "Jag gör det nu."
            elif query == "synthetic control characters":
                content = "synthetic\x1b[31m\nprose"
            elif query == "synthetic escaped secret":
                content = '{"role":"assistant","content":"synthetic-\\u0074oken","tool_calls":[]}'
            elif query == "synthetic escaped prose":
                content = 'Here: {"content":"synthetic-\\u0074oken"}'
            elif query == "synthetic duplicate secret":
                content = '{"role":"assistant","content":"synthetic-\\u0074oken","content":"ok","tool_calls":[]}'
            elif query == "synthetic flat plan":
                content = json.dumps({"role": "assistant", "content": "",
                    "tool_calls": [{"name": "list_repositories", "arguments": {}}]})
            elif query == "synthetic blank plan" and "Your previous answer could not be used" not in params["prompt"]:
                content = " "
            elif query == "synthetic write":
                if not results:
                    name = "lock_write_repository"
                elif len(results) == 1:
                    assert "synthetic locked" in results[0]["content"]
                    name = "create_process_model"
                else:
                    assert "synthetic created" in results[1]["content"]
                    name = None
                content = json.dumps({"role": "assistant", "content": "synthetic write complete" if name is None else "",
                    "tool_calls": [] if name is None else [{"function": {"name": name, "arguments": {}}}]})
            elif not results:
                content = json.dumps({"role": "assistant", "content": "", "tool_calls": [
                    {"function": {"name": "list_repositories", "arguments": {}}}]})
            else:
                content = json.dumps({"role": "assistant", "content": results[-1]["content"], "tool_calls": []})
        if params["prompt"].startswith("Choose a plan, run no tools"):
            query = json.loads(params["prompt"].split("Question as JSON data: ", 1)[1])
            if query == "synthetic planner timeout":
                time.sleep(60)
            if query == "synthetic planner failure":
                send({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32000, "message": "synthetic-private-sdk-error"}})
                continue
            if query == "synthetic response secret":
                content = '{"tool":"source_repositories","query":"synthetic-token","role_query":""}'
            elif query == "synthetic escaped secret":
                content = '{"tool":"source_repositories","query":"synthetic-\\u0074oken","role_query":""}'
            elif query == "synthetic malformed plan":
                content = "not json"
            else:
                tool = "delete_model" if query == "synthetic forbidden plan" else "source_repositories"
                content = json.dumps({"tool": tool, "query": "", "role_query": ""})
        if params["prompt"].startswith("synthetic-host-loop:"):
            envelope = json.loads(params["prompt"].removeprefix("synthetic-host-loop:"))
            messages = envelope["messages"]
            user = next(m["content"] for m in messages if m["role"] == "user").split("[/JAIne]\n\n", 1)[-1]
            if any(m["role"] == "tool" for m in messages):
                content = json.dumps({"role": "assistant", "content": "synthetic final answer"})
            elif user == "synthetic malformed":
                content = "not json"
            else:
                tool = ("delete_model" if user == "synthetic forbidden" else
                        "find_models" if user == "synthetic foreign repo" else "list_repositories")
                arguments = {"repositoryId": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"} if user == "synthetic foreign repo" else {}
                content = json.dumps({"role": "assistant", "content": "", "tool_calls": [
                    {"function": {"name": tool, "arguments": arguments}}
                ]})
        result = {"aborted": False, "messageId": "u1", "response": {
            "id": "answer", "timestamp": "2026-01-01T00:00:00Z",
            "type": "assistant.message", "data": {"messageId": "a1", "originatingMessageId": "u1", "content": content}
        }}
    else:
        result = {}
    send({"jsonrpc": "2.0", "id": request["id"], "result": result})
