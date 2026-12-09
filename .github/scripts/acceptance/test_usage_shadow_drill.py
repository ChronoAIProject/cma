"""Regression tests for the persisted shadow drill verdict."""

import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import usage_shadow_drill as runner


class FinalizationTests(unittest.TestCase):
    def run_drill(self, *, cleanup_failure=False, export_failure=False, scratch_failure=False,
                  status_failure=False):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            pins = root / "pins.json"
            runner.write_json(pins, {"cma": {}, "nyxid": {"test": "fixture"}})
            evidence = root / "evidence"
            argv = [
                "usage_shadow_drill", str(pins), str(evidence),
                "--cma-sha", "sender", "--nyxid-sha", "receiver", "--nyxid-base", "base",
            ]

            def export(destination):
                self.assertFalse((destination / "status.json").exists())
                runner.write_json(destination / "manifest.json", {"fixture": True})
                if export_failure:
                    raise OSError("synthetic export detail")
                runner.write_json(destination / "stages.json", {"stages": {}})

            with patch.object(sys, "argv", argv), \
                    patch.object(runner, "binary", return_value=root / "unused"), \
                    patch.object(runner, "Drill", autospec=True) as factory, \
                    patch.object(runner, "exercise", return_value={"events": 23}):
                drill = factory.return_value
                drill.stop.return_value = {"children_exited": True, "container_removed": True}
                if cleanup_failure:
                    drill.stop.side_effect = RuntimeError("synthetic cleanup detail")
                drill.export.side_effect = export
                if status_failure:
                    with patch.object(Path, "replace", side_effect=OSError("status commit failed")):
                        with self.assertRaisesRegex(OSError, "status commit failed"):
                            runner.main()
                elif scratch_failure:
                    scratch = tempfile.TemporaryDirectory()

                    def fail_scratch_cleanup():
                        original_cleanup()
                        raise OSError("synthetic scratch cleanup detail")

                    original_cleanup = scratch.cleanup
                    with patch.object(scratch, "cleanup", side_effect=fail_scratch_cleanup), \
                            patch.object(runner.tempfile, "TemporaryDirectory", return_value=scratch):
                        with self.assertRaisesRegex(OSError, "synthetic scratch cleanup detail"):
                            runner.main()
                elif export_failure:
                    with self.assertRaisesRegex(OSError, "synthetic export detail"):
                        runner.main()
                elif cleanup_failure:
                    with self.assertRaisesRegex(RuntimeError, "synthetic cleanup detail"):
                        runner.main()
                else:
                    runner.main()
                drill.stop.assert_called_once_with()
                drill.export.assert_called_once_with(evidence)

            self.assertEqual(runner.read(evidence / "manifest.json"), {"fixture": True})
            self.assertEqual((evidence / "stages.json").exists(), not export_failure)
            status_file = evidence / "status.json"
            if status_failure:
                self.assertFalse(status_file.exists())
                self.assertEqual({path.name for path in evidence.iterdir()}, {"manifest.json", "stages.json"})
                return None
            receipt = status_file.read_text(encoding="utf-8")
            self.assertNotIn("synthetic cleanup detail", receipt)
            self.assertNotIn("synthetic export detail", receipt)
            self.assertNotIn("synthetic scratch cleanup detail", receipt)
            return json.loads(receipt)

    def test_success_publishes_a_pass_after_cleanup_and_export(self):
        receipt = self.run_drill()
        self.assertEqual(receipt["status"], "passed")
        self.assertEqual(receipt["events"], 23)
        self.assertEqual(receipt["failed_stages"], [])
        self.assertTrue(receipt["cleanup_completed"])
        self.assertTrue(receipt["evidence_exported"])

    def test_cleanup_failure_keeps_the_receipt_incomplete_and_exports_evidence(self):
        receipt = self.run_drill(cleanup_failure=True)
        self.assertEqual(receipt["status"], "incomplete")
        self.assertEqual(receipt["failed_stages"], ["cleanup"])
        self.assertFalse(receipt["cleanup_completed"])
        self.assertTrue(receipt["evidence_exported"])

    def test_export_failure_keeps_the_receipt_incomplete_and_retains_partial_evidence(self):
        receipt = self.run_drill(export_failure=True)
        self.assertEqual(receipt["status"], "incomplete")
        self.assertEqual(receipt["failed_stages"], ["export"])
        self.assertTrue(receipt["cleanup_completed"])
        self.assertFalse(receipt["evidence_exported"])

    def test_cleanup_and_export_failures_are_both_recorded(self):
        receipt = self.run_drill(cleanup_failure=True, export_failure=True)
        self.assertEqual(receipt["status"], "incomplete")
        self.assertEqual(receipt["failed_stages"], ["cleanup", "export"])
        self.assertFalse(receipt["cleanup_completed"])
        self.assertFalse(receipt["evidence_exported"])

    def test_failed_status_commit_leaves_no_pass_or_temporary_status(self):
        self.run_drill(status_failure=True)

    def test_scratch_cleanup_failure_prevents_a_pass_after_successful_export(self):
        receipt = self.run_drill(scratch_failure=True)
        self.assertEqual(receipt["status"], "incomplete")
        self.assertEqual(receipt["failed_stages"], ["scratch_cleanup"])
        self.assertTrue(receipt["cleanup_completed"])
        self.assertTrue(receipt["evidence_exported"])


if __name__ == "__main__":
    unittest.main()
