"""Read-only prefill accounting for a bounded IMS event window. No prompt text is emitted."""
import argparse
import collections
import json
import math
from pathlib import Path
import sqlite3
import statistics

from ims_run_metrics import DEFAULT


def summary(samples):
    elapsed = sorted(ms for _, _, _, ms in samples if ms is not None)
    tokens = sum(n for n, _, _, _ in samples)
    cached = sum(c for _, c, _, _ in samples)
    return dict(calls=len(samples), inputTokens=tokens, cachedTokens=cached,
                cacheFraction=cached / tokens if tokens else None, uncachedTokens=tokens-cached,
                prefillSeconds=sum(ns for _, _, ns, _ in samples) / 1e9,
                timedCalls=len(elapsed),
                medianMs=statistics.median(elapsed) if elapsed else None,
                p95Ms=elapsed[math.ceil(.95 * len(elapsed))-1] if elapsed else None)


def measure(events):
    groups = collections.defaultdict(list)
    by_tool = collections.defaultdict(list)
    outcomes = collections.Counter()
    tools = []
    samples = []
    previous = None
    overlap = 0
    missing = 0
    briefs = 0
    for kind, raw in events:
        data = json.loads(raw or "{}")
        if kind == "tool.completed":
            tools.append(data.get("toolName") or "unknown")
            continue
        if kind != "provider.finished":
            continue
        preceding = "+".join(tools) or "(none)"
        tools.clear()
        outcome = data.get("outcome") or "unknown"
        outcomes[outcome] += 1
        if outcome != "completed":
            previous = None
            continue
        context = data.get("context") or {}
        if isinstance(context.get("briefParts"), list):
            briefs += 1
        reported = data.get("providerReported") or {}
        n, cached, ns = (reported.get(k) for k in ("inputTokens", "cachedInputTokens", "prefillNs"))
        if any(type(x) is not int or x < 0 for x in (n, cached, ns)) or cached > n:
            missing += 1
            previous = None
            continue
        prompt = data.get("prompt") or {}
        category = "unknown"
        if not cached:
            category = "cold"
        elif prompt.get("compared") == "previousRequest" and "firstDifference" in prompt:
            if (prompt["firstDifference"] is not None or prompt.get("settingsChanged")
                    or (prompt.get("tools") or {}).get("changed") or prompt.get("removedMessages")):
                category = "changed"
            elif (prompt.get("settingsChanged") is False
                  and (prompt.get("tools") or {}).get("changed") is False
                  and prompt.get("removedMessages") == 0):
                category = "append"
                if previous is not None:
                    overlap += max(0, previous - cached)
        previous = n
        sample = n, cached, ns, (data.get("measured") or {}).get("wallMs")
        samples.append(sample)
        groups[category].append(sample)
        by_tool[preceding].append(sample)
    return dict(outcomes=dict(outcomes), missingUsage=missing, callsWithBriefParts=briefs,
                measured=summary(samples),
                estimatedAppendOverlapTokens=overlap,
                byPrefix={k: summary(v) for k, v in groups.items()},
                afterTools={k: summary(v) for k, v in by_tool.items()})


def read_window(path, run, start, end):
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    try:
        db.execute("PRAGMA query_only=ON")
        rows = db.execute(
            "SELECT kind,data FROM events WHERE run_id=? AND seq BETWEEN ? AND ? "
            "AND kind IN ('provider.finished','tool.completed') ORDER BY seq",
            (run, start, end))
        report = measure(rows)
        if not report["outcomes"]:
            raise ValueError("No finished provider calls in this run and sequence range")
        return report
    finally:
        db.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", help="Exact run ID")
    parser.add_argument("--db", type=Path, default=Path(DEFAULT))
    parser.add_argument("--start", type=int, default=0, help="First event sequence (inclusive)")
    parser.add_argument("--end", type=int, default=2**63-1, help="Last event sequence (inclusive)")
    args = parser.parse_args()
    try:
        result = read_window(args.db, args.run, args.start, args.end)
    except (ValueError, sqlite3.Error) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
