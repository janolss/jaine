import json
import hashlib
import io
from email.message import Message
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

import proc
import verify_distribution


class VerifyDistributionTests(unittest.TestCase):
    def test_a_process_group_is_gone_only_when_it_is_not_found(self):
        for answer, alive in (
            (None, True),
            (PermissionError(1, "Operation not permitted"), True),
            (ProcessLookupError(3, "No such process"), False),
        ):
            with mock.patch.object(verify_distribution.os, "killpg", side_effect=answer, create=True):
                self.assertIs(verify_distribution.process_group_alive(1), alive)

    def test_web_requires_exact_packaged_assets(self):
        source = Path(verify_distribution.__file__).resolve().parent.parent / "web"

        def response(data, content_type):
            result = io.BytesIO(data)
            result.status = 200
            result.headers = Message()
            result.headers["Content-Type"] = content_type
            result.headers["Cache-Control"] = "no-store"
            return result

        def check(assets, bad_script):
            responses = [
                response(
                    b"stale" if bad_script and filename.endswith(".js")
                    else (source / filename).read_bytes(),
                    content_type,
                )
                for _, filename, content_type in assets
            ]
            opener = mock.Mock()
            opener.open.side_effect = responses
            with mock.patch("verify_distribution.urllib.request.build_opener", return_value=opener):
                verify_distribution.verify_web("http://127.0.0.1:1234", assets)

        assets = verify_distribution.SIMPLE_ASSETS
        check(assets, False)
        with self.assertRaisesRegex(RuntimeError, "simple/app.js"):
            check(assets, True)

    def test_removed_ui_routes_must_return_404(self):
        opener = mock.Mock()

        def not_found(url, **kwargs):
            raise verify_distribution.urllib.error.HTTPError(
                url, 404, "Not Found", None, None
            )

        opener.open.side_effect = not_found
        with mock.patch("verify_distribution.urllib.request.build_opener", return_value=opener):
            verify_distribution.verify_removed_ui("http://127.0.0.1:1234")
        self.assertEqual(
            [call.args[0] for call in opener.open.call_args_list],
            [
                "http://127.0.0.1:1234/ui",
                "http://127.0.0.1:1234/ui/",
                "http://127.0.0.1:1234/ui/app.js",
            ],
        )

        served = io.BytesIO(b"legacy UI")
        opener.open.side_effect = [served]
        with mock.patch("verify_distribution.urllib.request.build_opener", return_value=opener):
            with self.assertRaisesRegex(RuntimeError, "Removed /ui route is still available"):
                verify_distribution.verify_removed_ui("http://127.0.0.1:1234")

    def test_copilot_package_requires_exact_executable_and_license(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            package = root / "copilot"
            (package / "bin").mkdir(parents=True)
            cli = package / "bin" / ("copilot" + proc.EXE)
            license_path = package / "LICENSE.md"
            cli.write_bytes(b"synthetic cli")
            if not proc.WINDOWS:
                cli.chmod(0o755)
            license_path.write_bytes(b"synthetic license")
            cli_digest = hashlib.sha256(b"synthetic cli").hexdigest()
            with mock.patch("verify_distribution.fetch_copilot.CLI_SHA256", cli_digest), \
                    mock.patch.dict(verify_distribution.platforms.TARGETS["windows-x64"],
                                    copilot_cli_sha256=cli_digest), \
                    mock.patch("verify_distribution.fetch_copilot.LICENSE_SHA256", hashlib.sha256(b"synthetic license").hexdigest()):
                verify_distribution.verify_bundled_copilot(root)
                cli.write_bytes(b"modified")
                with self.assertRaisesRegex(ValueError, "checksum"):
                    verify_distribution.verify_bundled_copilot(root)
                cli.write_bytes(b"synthetic cli")
                license_path.unlink()
                with self.assertRaisesRegex(ValueError, "Missing"):
                    verify_distribution.verify_bundled_copilot(root)

    def test_incompatible_fixture_removes_additional_matches(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            agent = root / "jaine-agent"
            agent.write_text("test agent")
            manifest = root / "manifest.json"
            manifest.write_text(json.dumps({
                "compatibility": {
                    "jaine": "=0.3.0",
                    "additionalJaine": [{"jaine": "=0.3.1", "jaineRevision": "a" * 40}],
                },
            }))

            def run(args, **kwargs):
                fixture_manifest = Path(args[0]).parent.parent / "modelm8" / "manifest.json"
                compatibility = json.loads(fixture_manifest.read_text())["compatibility"]
                self.assertEqual(compatibility["jaine"], "=999.0.0")
                self.assertEqual(compatibility["additionalJaine"], [])
                return SimpleNamespace(returncode=1, stderr="modelM8 compatibility error")

            with mock.patch("verify_distribution.subprocess.run", side_effect=run):
                verify_distribution.verify_incompatible_version(agent, manifest)


if __name__ == "__main__":
    unittest.main()
