"""Exercise the pinned verifier's negative control protocol."""

import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

import proof_engine
from refusals import Refusal


class ControlDiagnostics(unittest.TestCase):
    def setUp(self):
        self.site = ("assertion failed", {("client.rs", 7)})
        self.summary = {"success": False, "encountered-vir-error": False,
                        "encountered-error": True, "errors": 1,
                        "is-verifying-entire-crate": True}
        self.failed = [{"def-path": "client::check", "success": False}]

    @staticmethod
    def diagnostic(message, line=7, **fields):
        spans = [] if line is None else [{"file_name": "client.rs", "is_primary": True, "line_start": line}]
        return {"$message_type": "diagnostic", "level": "error", "message": message,
                "spans": spans, "code": None, "children": [], **fields}

    def verify(self, *extra, trailer=None, raw="", status=1, stdout=None, edit_stderr=None):
        result = {"verus": {"version": proof_engine.VERSION}, "verification-results": self.summary,
                  "times-ms": {"smt": {"smt-run-module-times": [{"function-breakdown": self.failed}]}}}
        diagnostics = [self.diagnostic("assertion failed"), *extra]
        count = sum(d["level"] == "error" for d in diagnostics)
        summary = f"aborting due to {count} previous error" + ("s" if count > 1 else "")
        diagnostics.append(self.diagnostic(summary if trailer is None else trailer, None))
        stderr = "".join(json.dumps(item, ensure_ascii=False) + "\n" for item in diagnostics) + raw
        if edit_stderr is not None:
            stderr = edit_stderr(stderr)
        proc = subprocess.CompletedProcess([], status, json.dumps(result) if stdout is None else stdout, stderr)
        with patch.object(proof_engine, "executable", return_value=Path(sys.executable)), \
                patch.object(proof_engine.subprocess, "run", return_value=proc):
            return proof_engine.run(Path.cwd(), [], self.site)

    def refuse(self, *extra, **kwargs):
        with self.assertRaises(Refusal) as refused:
            self.verify(*extra, **kwargs)
        self.assertEqual(refused.exception.code, "PROOF-NEG-NOT-REJECTED")

    def test_complete_failure_with_additional_obligations(self):
        self.verify()
        self.failed.append({"def-path": "implementation", "success": False})
        self.summary["errors"] = 2
        self.verify(self.diagnostic("precondition not satisfied", 8),
                    self.diagnostic("postcondition not satisfied", 9),
                    self.diagnostic("unused import", 10, level="warning"),
                    trailer="aborting due to 3 previous errors; 1 warning emitted")

    def test_additional_requires_diagnostics_are_conclusive_proof_obligations(self):
        for message in ("requires not satisfied",
                        "Call to non-static function fails to satisfy `callee.requires(args)`"):
            with self.subTest(message=message):
                self.site = ("assertion failed", {("client.rs", 7)})
                self.verify(self.diagnostic(message, 12))
                self.site = ("assertion failed", {("client.rs", 12)})
                self.refuse(self.diagnostic(message, 12))

    def test_other_inconclusive_failures_invalidate_the_control(self):
        self.failed.append({"def-path": "client::other", "success": False})
        self.summary["errors"] = 2
        for message in ("function body check: resource limit (rlimit) exceeded",
                        "solver timed out", "unrecognized diagnostic"):
            with self.subTest(message=message):
                self.refuse(self.diagnostic(message, 25))

    def test_failed_function_and_whole_run_are_required(self):
        for field, bad in (("success", True), ("encountered-error", False), ("errors", 0),
                           ("encountered-vir-error", True), ("is-verifying-entire-crate", False)):
            with self.subTest(field=field), patch.dict(self.summary, {field: bad}):
                self.refuse()
        self.failed.clear()
        self.refuse()

    def test_incomplete_or_nonproof_diagnostics_are_refused(self):
        self.refuse(trailer="aborting due to 2 previous errors")
        self.refuse(trailer="aborting due to 1 previous error (timeout)")
        self.refuse(raw="unexpected verifier output")
        self.refuse(raw="{")
        self.refuse(self.diagnostic("assertion failed", 12, code={"code": "E0001"}))
        self.refuse(self.diagnostic("assertion failed", None))
        self.refuse(self.diagnostic("resource limit exceeded", 12, level="note"))
        self.refuse(self.diagnostic("postcondition not satisfied", 12,
                                    children=[self.diagnostic("timeout", 12)]))
        self.refuse(self.diagnostic("assertion failed", 10, children=[None]))
        self.refuse(self.diagnostic("assertion failed", 10, children=[
            self.diagnostic("context", level="note", children=[self.diagnostic("timeout", level="note")])]))
        self.refuse(status=124)

    def test_expected_primary_location_is_still_required(self):
        self.site = ("assertion failed", {("client.rs", 10)})
        self.refuse()
        self.site = ("postcondition not satisfied", {("client.rs", 7)})
        self.refuse()
        self.site = ("assertion failed", set())
        self.refuse()

    def test_abort_trailer_accounts_for_warnings_and_ends_the_stream(self):
        warning = self.diagnostic("unused import", 8, level="warning")
        self.verify(warning, trailer="aborting due to 1 previous error; 1 warning emitted")
        self.refuse(warning)
        self.refuse(warning, trailer="aborting due to 1 previous error; 2 warnings emitted")
        self.refuse(trailer="aborting due to 1 previous error; 1 warning emitted")
        self.refuse(raw=json.dumps(self.diagnostic("context", level="note")) + "\n")

    def test_read_context_as_json_lines_and_preserve_lint_identifiers(self):
        self.verify(self.diagnostic("context\u2028continued", level="note"))
        warning = self.diagnostic("unused variable: `timeout`", 8, level="warning", children=[
            self.diagnostic("if this is intentional, prefix it with an underscore: `_timeout`", level="help"),
        ])
        self.verify(warning, trailer="aborting due to 1 previous error; 1 warning emitted")
        self.refuse(self.diagnostic("context", level="note", children=[self.diagnostic("context", level=[])]))

    def test_invalid_stdout_cannot_supply_failed_functions(self):
        self.refuse(stdout='{"verification-results":')
        with patch.dict(self.failed[0], {"success": 0}):
            self.refuse()
        with patch.dict(self.failed[0], {"def-path": ""}):
            self.refuse()

    def test_compiler_lints_can_name_timeout_identifiers(self):
        trailer = "aborting due to 1 previous error; 1 warning emitted"
        for message in ("unused import: `sample::timeout`", "function `timeout` is never used"):
            with self.subTest(message=message):
                self.verify(self.diagnostic(message, level="warning"), trailer=trailer)
        warning = self.diagnostic("unused import: `sample::timeout`", level="warning", children=[
            self.diagnostic("solver timed out", level="note"),
        ])
        self.refuse(warning, trailer=trailer)

    def test_function_breakdown_rejects_duplicate_paths(self):
        self.failed.append({"def-path": "client::check", "success": True})
        self.refuse()

    def test_summary_counts_distinct_raw_paths(self):
        self.failed[:] = [
            {"def-path": f"<Sample as std::convert::From<{source}>>::from", "success": False}
            for source in ("u32", "u64")
        ]
        other = self.diagnostic("postcondition not satisfied", 8)
        self.refuse(other)
        self.summary["errors"] = 2
        self.verify(other)

    def test_invalid_version_type_is_a_control_refusal(self):
        self.refuse(stdout='{"verus": {"version": []}, "verification-results": {}}')

    def test_duplicate_message_cannot_hide_a_resource_limit(self):
        diagnostic = self.diagnostic("postcondition not satisfied", 8)
        self.verify(diagnostic)
        self.refuse(diagnostic, edit_stderr=lambda stderr: stderr.replace(
            '"message": "postcondition not satisfied"',
            '"message": "function body check: resource limit (rlimit) exceeded", '
            '"message": "postcondition not satisfied"', 1))

    def test_duplicate_function_status_is_a_control_refusal(self):
        result = self.verify()
        stdout = json.dumps(result).replace('"def-path": "client::check", "success": false',
                                          '"def-path": "client::check", "success": true, "success": false', 1)
        self.refuse(stdout=stdout)
