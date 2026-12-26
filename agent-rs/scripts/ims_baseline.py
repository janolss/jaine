"""K00: verify an IMS sample and compare it with a recorded run, without exporting source text."""

import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import unicodedata

from ims_run_metrics import DEFAULT


def normalize(name):
    return unicodedata.normalize("NFC", name.replace("\\", "/"))


def fingerprint(files):
    encoded = json.dumps(files, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(encoded.encode()).hexdigest()


def sample(folder, checksums):
    folder = folder.resolve(strict=True)
    prefix = normalize(folder.relative_to(checksums.resolve().parent).as_posix()) + "/"
    expected = {}
    for line in checksums.read_text(encoding="utf-8").splitlines():
        digest, name = line.split("  ", 1)
        name = normalize(name)
        if name.startswith(prefix):
            key = name[len(prefix):]
            if key in expected or not re.fullmatch("[0-9a-f]{64}", digest):
                raise ValueError(f"Invalid checksum entry: {name}")
            expected[key] = digest
    if not expected:
        raise ValueError("No matching sample in checksum list")
    files = {}
    for path in folder.rglob("*"):
        if path.is_symlink():
            raise ValueError(f"Unexpected symlink: {path.name}")
        if path.is_file() and path.name != ".DS_Store":
            name = normalize(path.relative_to(folder).as_posix())
            if name in files or name not in expected:
                raise ValueError(f"Unexpected file: {name}")
            files[name] = hashlib.sha256(path.read_bytes()).hexdigest()
    if files != expected:
        raise ValueError("Missing or changed files: " + ", ".join(
            k for k in expected if files.get(k) != expected[k]))
    return {"sample": prefix.rstrip("/"), "files": len(files), "sha256": fingerprint(files)}


def measure(rows):
    counts, outcomes = Counter(), Counter()
    tools = {}
    starts = {}
    elapsed = Counter()
    first = last = None
    for kind, at, raw in rows:
        first = at if first is None else first
        last = at
        counts[kind] += 1
        data = json.loads(raw)
        if kind == "decision.requested":
            starts[data["decisionId"]] = at
        elif kind in ("decision.approved", "decision.changesRequested"):
            start = starts.pop(data["decisionId"], None)
            if start is not None:
                elapsed["decision"] += at - start
        elif kind == "structured.finished":
            elapsed["structured"] += (data.get("measured") or {}).get("wallMs") or 0
            counts["structuredTruncated"] += bool(data.get("outputTruncated"))
        elif kind == "provider.finished":
            outcomes[data.get("outcome", "unknown")] += 1
            wall = (data.get("measured") or {}).get("wallMs")
            if wall is None:
                counts["missingWall"] += 1
            else:
                elapsed["agent"] += wall
            counts["truncated"] += bool(data.get("outputTruncated"))
        elif kind.startswith("tool.") and data.get("toolCallId"):
            key = ((data.get("inference") or {}).get("requestId"), data["toolCallId"])
            if kind == "tool.started":
                tools[key] = at
            elif kind == "tool.completed" and key in tools:
                elapsed["tool"] += at - tools.pop(key)
                counts["paired"] += 1
    if first is None:
        raise ValueError("No events for run")
    return {
        "observedMs": last - first, "answeredDecisionWaitMs": elapsed["decision"],
        "unansweredDecisions": len(starts), "decisionRequests": counts["decision.requested"],
        "resumes": counts["resume.requested"], "redos": counts["run.redo"],
        "agentCalls": counts["provider.finished"], "outcomes": dict(outcomes),
        "truncated": counts["truncated"], "agentMeasuredMs": elapsed["agent"],
        "missingAgentDurations": counts["missingWall"], "toolMeasuredMs": elapsed["tool"],
        "toolStarts": counts["tool.started"], "pairedTools": counts["paired"],
        "separateStructuredCalls": counts["structured.finished"] or None,
        "structuredMeasuredMs": elapsed["structured"] if counts["structured.finished"] else None,
        "structuredTruncated": counts["structuredTruncated"] if counts["structured.finished"] else None, "manualInterventions": None,
    }


def run_report(db_path, prefix):
    with sqlite3.connect(db_path.resolve().as_uri() + "?mode=ro", uri=True) as db:
        db.execute("BEGIN")
        matches = db.execute(
            "SELECT run_id, project_id, source_manifest_id, agent, instruction_version, state "
            "FROM runs WHERE substr(run_id,1,length(?))=?", (prefix, prefix)).fetchall()
        if len(matches) != 1:
            raise ValueError("Specify a unique run id or prefix")
        run, project, manifest, agent, version, state = matches[0]
        path = db_path.parent.parent / "ims-sources" / project / manifest / "manifest.json"
        sources = json.loads(path.read_text(encoding="utf-8"))["sources"]
        files = {normalize(row["name"]): row.get("originalSha256") for row in sources}
        if len(files) != len(sources) or not files or not all(files.values()):
            raise ValueError("Run has ambiguous or missing source fingerprints")
        config = json.loads(agent)
        result = measure(db.execute(
            "SELECT kind, at, data FROM events WHERE run_id=? ORDER BY seq", (run,)))
        return dict(result, run=run, state=state, plan=version, files=len(files),
                    sha256=fingerprint(files), configuration={key: config.get(key) for key in
                    ("provider", "model", "reasoningEffort", "reasoningByPhase")})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sample", type=Path, help="One source folder below the checksum list")
    parser.add_argument("--checksums", type=Path, default=Path("SHA256SUMS"))
    parser.add_argument("--db", type=Path, default=Path(DEFAULT))
    parser.add_argument("--run", help="Unique run prefix. Without --sample, report only.")
    args = parser.parse_args()
    if not args.sample and not args.run:
        parser.error("Supply --sample, --run or both")
    result = {}
    try:
        if args.sample:
            result["sample"] = sample(args.sample, args.checksums)
        if args.run:
            result["run"] = run_report(args.db, args.run)
            if args.sample and result["sample"]["sha256"] != result["run"]["sha256"]:
                parser.error("Run source files differ from sample. Do not compare these results.")
    except (OSError, sqlite3.Error, ValueError, KeyError) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
