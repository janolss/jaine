import json
from pathlib import Path
import sqlite3
import tempfile
import unittest

from ims_prefill import measure, read_window


def call(n, cached, ns=1000000000, **changes):
    prompt = dict(compared="previousRequest", firstDifference=None, removedMessages=0,
                  settingsChanged=False, tools=dict(changed=False))
    prompt.update(changes)
    return "provider.finished", json.dumps(dict(
        outcome="completed", providerReported=dict(
            inputTokens=n, cachedInputTokens=cached, prefillNs=ns),
        prompt=prompt, measured=dict(wallMs=1234)))


class PrefillTest(unittest.TestCase):
    def test_weighted_cache_and_multiple_tools(self):
        rows = [call(100, 0), ("tool.completed", '{"toolName":"read"}'),
                ("tool.completed", '{"toolName":"review"}'), call(120, 80),
                call(90, 50, firstDifference={"index": 1}),
                call(90, 50, settingsChanged=True)]
        result = measure(rows)
        self.assertEqual(result["measured"]["cacheFraction"], 180/400)
        self.assertEqual(result["estimatedAppendOverlapTokens"], 20)
        self.assertEqual(result["byPrefix"]["changed"]["calls"], 2)
        self.assertEqual(result["afterTools"]["read+review"]["prefillSeconds"], 1)
        self.assertEqual(sum(v["calls"] for v in result["afterTools"].values()), 4)

    def test_missing_data_and_interruption_break_continuity(self):
        rows = [call(100, 0), call(110, None),
                ("provider.finished", '{"outcome":"cancelled"}'), call(125, 90)]
        result = measure(rows)
        self.assertEqual(result["missingUsage"], 1)
        self.assertEqual(result["outcomes"], {"completed": 3, "cancelled": 1})
        self.assertEqual(result["estimatedAppendOverlapTokens"], 0)

    def test_unknown_prompt_and_restart(self):
        kind, raw = call(90, 50)
        data = json.loads(raw)
        del data["prompt"]["tools"]
        data["context"] = {"briefParts": [{"id": "runState"}]}
        result = measure([(kind, json.dumps(data))])
        self.assertEqual(result["byPrefix"]["unknown"]["calls"], 1)
        self.assertEqual(result["callsWithBriefParts"], 1)

    def test_read_only_window(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "sample #1.db"
            with self.assertRaises(sqlite3.OperationalError):
                read_window(path, "a", 1, 2)
            self.assertFalse(path.exists())
            db = sqlite3.connect(path)
            db.execute("CREATE TABLE events(run_id,seq,kind,data)")
            for run, seq in [("a", 1), ("a", 2), ("a", 3), ("ab", 2)]:
                db.execute("INSERT INTO events VALUES(?,?,?,?)", (run, seq, *call(10, 0)))
            db.commit()
            db.close()
            self.assertEqual(read_window(path, "a", 1, 2)["measured"]["calls"], 2)
            with self.assertRaises(ValueError):
                read_window(path, "a", 4, 5)
