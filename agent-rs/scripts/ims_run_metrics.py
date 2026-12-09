#!/usr/bin/env python3
"""Evaluation figures for IMS runs, read from ims-runs.sqlite3.

    python3 scripts/ims_run_metrics.py [path-to-ims-runs.sqlite3] [runId-prefix]

Per run: inference and tool calls, information needs, searches answered without searching,
decision readiness checks, evidence JAIne registered itself and decision requests that failed
on a known administrative requirement. For the build: items done of the work list and, per item,
seconds, tool calls, source reads and modelM8 calls from its start to its finish (or to the last
event when it is still open).
"""
import json
import os
import sqlite3
import sys

DEFAULT = os.path.expanduser("~/Library/Application Support/JAIne/Data/ims-runs/ims-runs.sqlite3")


def figures(db, run):
    rows = db.execute("SELECT kind, data, at FROM events WHERE run_id=? ORDER BY seq", (run,)).fetchall()
    data = lambda text: json.loads(text) if text else {}
    out = {"inferenceCalls": 0, "generatedTokens": 0, "inferenceSeconds": 0, "toolCalls": 0, "searches": 0, "searchesReused": 0,
           "needChanges": 0, "needsReopened": 0, "readinessChecks": 0, "readinessNotReady": 0,
           "autoEvidence": {}, "failedDecisionRequests": 0}
    items, open_item = [], None
    close = lambda at, finished: items.append({
        "itemId": open_item["id"], "level": open_item["level"], "finished": finished, "seconds": round((at - open_item["at"]) / 1000),
        "toolCalls": open_item["calls"], "sourceReads": open_item["reads"], "modelM8Calls": open_item["modelm8"]})
    last = 0
    for kind, text, at in rows:
        d = data(text)
        last = at
        if kind == "item.changed":
            out["itemsDone"], out["itemsTotal"] = d.get("done"), d.get("total")
            if open_item and (d.get("action") == "finished" or d.get("itemId") != open_item["id"]):
                close(at, d.get("action") == "finished")
                open_item = None
            if d.get("action") == "started":
                open_item = {"id": d.get("itemId"), "level": d.get("level"), "at": at, "calls": 0, "reads": 0, "modelm8": 0}
        elif kind == "tool.started" and open_item:
            name = d.get("toolName") or ""
            open_item["calls"] += 1
            open_item["reads"] += name == "ims_source_read"
            open_item["modelm8"] += not name.startswith("ims_")
        if kind == "provider.finished":
            out["inferenceCalls"] += 1
            reported = d.get("providerReported") or {}
            out["generatedTokens"] += reported.get("outputTokens") or 0
            out["inferenceSeconds"] += round((reported.get("totalNs") or 0) / 1e9)
        elif kind == "tool.started":
            out["toolCalls"] += 1
            out["searches"] += d.get("toolName") == "ims_source_search"
        elif kind == "tool.completed":
            if d.get("toolName") == "ims_request_decision" and not d.get("ok", True) and "current evidence is required" in str(d.get("error", "")):
                out["failedDecisionRequests"] += 1
        elif kind == "search.reused":
            out["searchesReused"] += 1
        elif kind == "need.changed":
            out["needChanges"] += 1
            out["needsReopened"] += bool(d.get("reopened"))
            out["needsTotal"] = d.get("needsTotal")
            out["needsStillOpen"] = d.get("needsStillOpen")
        elif kind == "readiness.checked":
            out["readinessChecks"] += 1
            out["readinessNotReady"] += not d.get("ready")
        elif kind == "evidence.auto":
            out["autoEvidence"][d.get("itemId")] = d.get("outcome")
    if open_item:
        close(last, False)
    if items:
        out["items"] = items
    return out


def main():
    path = sys.argv[1] if len(sys.argv) > 1 else DEFAULT
    prefix = sys.argv[2] if len(sys.argv) > 2 else ""
    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    for (run,) in db.execute("SELECT run_id FROM runs WHERE run_id LIKE ? ORDER BY rowid", (prefix + "%",)).fetchall():
        print(run[:8], json.dumps(figures(db, run), ensure_ascii=False))


if __name__ == "__main__":
    main()
