from pathlib import Path
import sys
import tempfile
import unittest

import proc


class ProcTests(unittest.TestCase):
    def test_environment_keeps_every_user_directory_in_the_home(self):
        with tempfile.TemporaryDirectory() as temp:
            env = proc.base_env(temp, {"X": "1"})
            self.assertEqual(env["HOME"], temp)
            self.assertEqual(env["X"], "1")
            self.assertEqual(proc.web_env(temp)["JAINE_NO_BROWSER"], "1")
            if proc.WINDOWS:
                self.assertTrue(env["LOCALAPPDATA"].startswith(temp))
                self.assertEqual(proc.data_dir(temp), Path(temp) / "AppData/Local/JAIne/Data")

    def test_a_stub_runs_and_leaves_its_marker(self):
        with tempfile.TemporaryDirectory() as temp:
            marker = Path(temp) / "ran"
            stub = proc.write_stub(Path(temp) / "tool", marker)
            self.assertTrue(proc.is_executable(stub))
            process = proc.start([stub], env=proc.base_env(temp))
            self.assertEqual(process.wait(timeout=20), 0)
            self.assertTrue(marker.exists())

    def test_a_process_is_killed_with_its_tree(self):
        process = proc.start([sys.executable, "-c", "import time; time.sleep(60)"])
        self.assertTrue(proc.pid_alive(process.pid))
        proc.kill_tree(process)
        self.assertIsNotNone(process.poll())
        self.assertFalse(proc.pid_alive(process.pid))


if __name__ == "__main__":
    unittest.main()
