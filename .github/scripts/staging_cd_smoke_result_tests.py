"""Smoke diagnostics survive the boundary and the retained receipt projection."""
from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import staging_cd_invoke as invoke
import staging_cd_invoke_tests
from staging_cd_deploy_result import report
from staging_cd_receipts import sha256
import staging_cd_smoke_result as smoke
from staging_cd_receipts_tests import fixture_receipt
from staging_cd_set import private_document, release_set


def packet(path, phase, binding, fields):
    target = path.with_name("smoke-" + phase)
    target.write_bytes(binding.encode() + b" " + fields + b"\n")
    target.chmod(0o600)
    return target


class SmokeResultTests(unittest.TestCase):
    def test_reports_failed_release_and_recovery_through_the_existing_receipt(self):
        for code in (10, 20, 30):
            with self.subTest(code=code), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                env = staging_cd_invoke_tests.InvokeTests().environment(root)

                def runner(_script, path, _mode, _started, child):
                    self.assertEqual(child["CD_REPORT_SMOKE"], "1")
                    print("fixture-private-stdout")
                    binding = sha256(json.loads(path.read_text()))
                    packet(path, "release", binding, b"smoke_web_prepare_overlap_in_window unknown unknown")
                    if code == 20:
                        packet(path, "recovery", binding, b"smoke_body_size 2xx -12")
                    return code

                deploy = invoke.deploy

                def with_fixture(values, masker, **callbacks):
                    return deploy(values, masker, lambda _: root / "deploy_set.py", runner,
                                  policy_reader=lambda *a, **kw: ["web"], **callbacks)

                with (
                    patch.dict(os.environ, env, clear=True),
                    patch.object(invoke, "require_current_versions"),
                    patch.object(invoke, "deploy", side_effect=with_fixture),
                    redirect_stdout(io.StringIO()) as stdout,
                ):
                    self.assertEqual(invoke.main(), code)
                self.assertEqual(stdout.getvalue().count("assertion=smoke_web_prepare_overlap_in_window"), 1)
                self.assertNotIn("fixture-private-stdout", stdout.getvalue())
                if code == 20:
                    self.assertIn("expected_byte_delta=0 observed_byte_delta=-12", stdout.getvalue())
                local = json.loads((root / "public-deployment" / "deployment.json").read_text())
                self.assertEqual(local["components"]["web"]["state"], "unverified")
                step = Path(env["GITHUB_OUTPUT"]).read_text()
                public_job = root / "report"
                public_job.mkdir()
                propagated = report(dict(
                    env, RUNNER_TEMP=str(public_job),
                    CD_COMPONENT_RESULT=step.removeprefix("component_result=").strip(),
                ))
                self.assertEqual(propagated, local)

    def test_unsafe_transport_and_unrecognized_fields(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "release.json"
            request = {"schema": 1}
            binding = sha256(request)
            p = packet(path, "release", "0" * 64, b"smoke_body_size 2xx 1")
            self.assertEqual(smoke.read(path, request), {})
            p = packet(path, "release", binding, b"smoke_body_size 2xx 1")
            p.chmod(0o644)
            self.assertEqual(smoke.read(path, request), {})
            p = packet(path, "release", binding, b"smoke_body_size 2xx 1")
            original = path.with_name("packet-fixture")
            p.rename(original)
            p.symlink_to(original)
            self.assertEqual(smoke.read(path, request), {})
            p.unlink()
            packet(path, "release", binding, b"fixture.invalid 2xx 1")
            packet(path, "recovery", binding, b"smoke_body_size fixture.invalid 3147483648")
            failures = smoke.read(path, request)
            self.assertEqual(failures["release"], smoke.projection(None, None, None))
            self.assertEqual(failures["recovery"]["observed"], {
                "status_class": "unknown", "byte_delta": "unknown",
            })
            with redirect_stdout(io.StringIO()) as stdout:
                smoke.emit(failures)
            self.assertNotIn("fixture.invalid", stdout.getvalue() + json.dumps(failures))
            self.assertTrue(smoke.valid(failures))
            failures["recovery"]["expected"]["byte_delta"] = 0.0
            self.assertFalse(smoke.valid(failures))
            with redirect_stdout(io.StringIO()) as stdout:
                smoke.emit(failures)
            self.assertEqual(stdout.getvalue(), "")

    def test_pointer_app_subrequest_uses_its_own_binding(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / "release.json"
            receipts = {name: fixture_receipt(component=name) for name in ("am", "runtime")}
            request = {"schema": 2}
            subrequest = private_document(release_set({"am": receipts["am"]}))
            (root / "apps").mkdir()
            packet(root / "apps" / path.name, "release", sha256(subrequest), b"smoke_http_status 4xx unknown")
            self.assertEqual(smoke.read_release(path, request, receipts), {})
            self.assertEqual(smoke.read_release(path, request, receipts, pointer_enabled=True), {
                "release": smoke.projection("smoke_http_status", "4xx", None)
            })
