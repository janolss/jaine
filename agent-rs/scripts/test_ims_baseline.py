import hashlib
import json
from pathlib import Path
import sqlite3
import tempfile
import unittest

from ims_baseline import measure, run_report, sample


class BaselineTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.folder = self.root / "sample"
        self.folder.mkdir()
        self.source = self.folder / "å a.txt"
        self.source.write_bytes(b"sample")
        self.digest = hashlib.sha256(b"sample").hexdigest()
        self.sums = self.root / "SHA256SUMS"
        self.sums.write_text(f"{self.digest}  sample/å a.txt\n", encoding="utf-8")

    def test_drift(self):
        self.assertEqual(sample(self.folder, self.sums)["files"], 1)
        self.source.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "changed"):
            sample(self.folder, self.sums)
        self.source.unlink()
        with self.assertRaisesRegex(ValueError, "Missing"):
            sample(self.folder, self.sums)
        (self.folder / "extra").write_bytes(b"sample")
        with self.assertRaisesRegex(ValueError, "Unexpected"):
            sample(self.folder, self.sums)

    def test_manifest_matches_across_unicode_normalization(self):
        path = self.root / "ims-runs" / "test.sqlite3"
        path.parent.mkdir()
        manifest = self.root / "ims-sources" / "p" / "m" / "manifest.json"
        manifest.parent.mkdir(parents=True)
        manifest.write_text(json.dumps({"sources": [
            {"name": "a\u030a a.txt", "originalSha256": self.digest}]}))
        with sqlite3.connect(path) as db:
            db.executescript("""
                CREATE TABLE runs(run_id, project_id, source_manifest_id, agent, instruction_version, state);
                INSERT INTO runs VALUES ('abc','p','m','{}','v3','completed'),('abd','p','m','{}','v3','stopped');
                CREATE TABLE events(run_id, seq, kind, at, data);
                INSERT INTO events VALUES ('abc',1,'run.started',100,'{}');
            """)
        with self.assertRaisesRegex(ValueError, "unique"):
            run_report(path, "ab")
        self.assertEqual(run_report(path, "abc")["sha256"], sample(self.folder, self.sums)["sha256"])

    def test_metrics_keep_unmeasured_calls_separate(self):
        result = measure([
            ("provider.finished", 10, '{"measured":{"wallMs":5},"outcome":"completed"}'),
            ("tool.started", 12, '{"toolCallId":"a"}'),
            ("tool.completed", 16, '{"toolCallId":"a"}'),
            ("decision.requested", 20, '{"decisionId":"d"}'),
            ("decision.approved", 100, '{"decisionId":"d"}'),
            ("provider.finished", 120, '{"outcome":"cancelled"}'),
        ])
        self.assertEqual(result["observedMs"], 110)
        self.assertEqual(result["answeredDecisionWaitMs"], 80)
        self.assertEqual(result["agentMeasuredMs"], 5)
        self.assertEqual(result["toolMeasuredMs"], 4)
        self.assertEqual(result["missingAgentDurations"], 1)
        self.assertIsNone(result["separateStructuredCalls"])
