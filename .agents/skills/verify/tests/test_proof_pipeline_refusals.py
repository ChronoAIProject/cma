"""Exercise refusal reporting with isolated compiler inventories."""

from contextlib import redirect_stderr, redirect_stdout
from dataclasses import asdict
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import cli
from inventory import Function, Inventory
import pipeline
from proof_pipeline import Session
from refusals import Refusal, diagnostic
from scope import Selection


CALL = {
    "code": "INV-CALL",
    "detail": "pointer_only (lib.rs) needs call evidence: unresolved call target at 2:28",
    "fix": ("Expose the concrete data projection or register the callee's rule "
            "and prove the caller forwards the required values."),
}
DECISION = {
    "code": "INV-DECISION",
    "detail": "comparison in no decision row decision_last",
    "fix": "Classify the decision and register its rule and boundary test.",
}
REVIEW = {
    "code": "RULE-ACCEPTANCE",
    "crate": "left",
    "function": "",
    "kind": "acceptance",
    "old": None,
    "new": {"proved": "1"},
    "file": "api/formal/accepted.tsv",
    "line": 1,
}
ORDERS = (
    (("left", "right"), [CALL, DECISION]),
    (("right", "left"), [DECISION, CALL]),
)


class ProofPipelineRefusalTests(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.skill = self.root / ".agents/skills/verify"
        marker = "formal: no decision — carries the result"
        cases = {
            "left": ("pointer_only", "fn pointer_only(f: fn()) { f() }",
                     {"choice": True, "call_gaps": ("unresolved call target at 2:28",)}),
            "right": ("decision_last", "fn decision_last(n: u32) -> bool { n != 0 }", {"choice": True, "decision": "comparison"}),
        }
        self.packages = {}
        self.inventories = {}
        for package, (name, source, flags) in cases.items():
            crate = self.root / "api/crates" / package
            (crate / "src").mkdir(parents=True)
            (crate / "src/lib.rs").write_text(f"/// {marker}\n{source}\n", encoding="utf-8")
            self.packages[package] = {"manifest_path": str(crate / "Cargo.toml"), "name": package}
            self.inventories[package] = Inventory(
                functions={name: Function("lib.rs", 2, 2, 2, source, docs=marker, **flags)}
            )

    def check_output(self, order, *, as_json):
        def plan(_checkout, args):
            selection = Selection(None, "fixture", [], args.crate, args.crate, [], False, "isolated compiler inventories")
            result = {
                "schema": 1,
                "mode": "comparison",
                "scope": "workspace",
                "selection": asdict(selection),
                "phases": [{"id": "inventory", "required": True, "reason": None}],
                "models": [],
                "suites": {},
                "functions": [],
                "review": [],
                "refusals": [],
            }
            return result, self.packages, selection

        def configure(session):
            session.report.entries.append(REVIEW)

        def inspect(package, *_args):
            return self.inventories[package["name"]], []

        argv = ["check", "--base", "fixture", "--phase", "inventory"]
        for name in order:
            argv.extend(["--crate", name])
        if as_json:
            argv.append("--json")
        stdout, stderr = StringIO(), StringIO()
        with (patch.object(pipeline, "plan", plan), patch.object(Session, "configure", configure),
              patch("proof_pipeline.inspect", side_effect=inspect),
              redirect_stdout(stdout), redirect_stderr(stderr)):
            status = cli.main(self.skill, argv)
        return status, stdout.getvalue(), stderr.getvalue()

    def test_check_json_reports_each_refusal_and_remedy_in_package_order(self):
        for order, expected in ORDERS:
            with self.subTest(order=order):
                status, stdout, stderr = self.check_output(order, as_json=True)
                self.assertEqual(status, 1)
                self.assertEqual(stderr, "")
                result = json.loads(stdout)
                self.assertEqual(result["status"], "failed")
                self.assertEqual(result["phases"][0]["status"], "failed")
                self.assertEqual(result["review"], [dict(REVIEW, label="proof-rule-change")])
                self.assertEqual(result["refusals"], expected)

    def test_check_text_prints_each_detail_and_remedy_once(self):
        for order, expected in ORDERS:
            with self.subTest(order=order):
                status, stdout, stderr = self.check_output(order, as_json=False)
                self.assertEqual(status, 1)
                self.assertIn("Result: failed\n", stdout)
                self.assertIn("inventory: failed\n", stdout)
                self.assertIn(json.dumps(dict(REVIEW, label="proof-rule-change"), sort_keys=True), stdout)
                messages = [f"[{row['code']}] {row['detail']}\n{row['fix']}\n" for row in expected]
                self.assertEqual(stderr, "".join(messages))

    def test_check_single_package_keeps_legacy_first_diagnostic(self):
        status, stdout, stderr = self.check_output(("left",), as_json=True)
        self.assertEqual(status, 1)
        self.assertEqual(stderr, "")
        self.assertEqual(json.loads(stdout)["refusals"], [
            dict(CALL, detail="[INV-CALL] " + CALL["detail"]),
        ])

    def test_inventory_error_keeps_each_structured_detail_even_for_the_same_code(self):
        selection = Selection(None, "fixture", [], ["left", "right"], ["left", "right"], [], False, "fixture")
        session = Session(None, {}, selection, "comparison")
        self.addCleanup(session.close)
        session.errors = [
            Refusal(CALL["code"], CALL["detail"]),
            FileNotFoundError("missing inventory input\nretry after restoring the file"),
            Refusal(CALL["code"], "another function needs call evidence: unresolved call target"),
        ]
        with patch.object(session, "prepare"), self.assertRaises(Refusal) as raised:
            session.run("inventory")
        self.assertEqual(diagnostic(raised.exception), CALL)
        self.assertEqual(raised.exception.fields["additional_refusals"], [
            diagnostic(session.errors[1]),
            dict(CALL, detail="another function needs call evidence: unresolved call target"),
        ])

    def test_legacy_aggregate_keeps_first_code_and_all_details(self):
        selection = Selection("base", "head", [], ["sample"], ["sample"], [], False, "fixture")
        compatibility = Selection(None, "head", [], ["sample", "other"], [], [], False, "fixture")
        for mode, scope in (("crate-comparison", selection), ("diagnostic", compatibility)):
            with self.subTest(mode=mode):
                session = Session(None, {}, scope, mode)
                self.addCleanup(session.close)
                session.errors = [
                    Refusal("ACCEPT-COUNT", "Proof count decreased for sample"),
                    Refusal("INV-DECISION", "branch in no decision row more"),
                ]
                session.report.entries.append(REVIEW)
                with patch.object(session, "prepare"), self.assertRaises(Refusal) as raised:
                    session.run("inventory", diagnostic_only=mode == "crate-comparison")
                self.assertEqual(diagnostic(raised.exception), {
                    "code": "ACCEPT-COUNT",
                    "detail": "[ACCEPT-COUNT] Proof count decreased for sample\n"
                              "[INV-DECISION] branch in no decision row more",
                    "fix": "Reconcile the count with all proved decisions. Review any reduction against the base.",
                })
                self.assertEqual(raised.exception.fields, {
                    "review": [dict(REVIEW, label="proof-rule-change")],
                })

    def boundary_check(self, *, mode="crate-comparison", error=None, record=True, invalid=False,
                       phase="boundary-tests", extra=None, repeat=False, write=False):
        package = self.packages["left"]
        package["targets"] = [{"kind": ["test"], "name": "boundary"}]
        formal = self.root / "api/crates/left/formal"
        formal.mkdir(exist_ok=True)
        (formal / "obligations.tsv").write_text(
            "function\tkind\tstatus\tdecision\treason\tcategory\tlink\n"
            "pointer_only\tno decision\tno decision\tcarries the result\tforward data\tvalue\tcase_b\n")
        fn = self.inventories["left"].functions["pointer_only"]
        fn.call_records_complete = record
        if record:
            fn.call_gaps = ("no concrete callee body for this dispatch at src/lib.rs:2:28",)
        if invalid:
            self.inventories["left"].functions["second"] = self.inventories["right"].functions["decision_last"]
            (self.root / "api/crates/left/src/lib.rs").write_text(
                (self.root / "api/crates/left/src/lib.rs").read_text() +
                (self.root / "api/crates/right/src/lib.rs").read_text())
            other = self.inventories["left"].functions["second"]
            other.start = other.end = other.body = 4
        selection = Selection("tree", "revision", [], ["left"], ["left"], [], False, "fixture")
        result = {"mode": mode, "phases": [{"id": phase, "required": True}],
                  "refusals": [], "review": []}
        checkout = SimpleNamespace(root=self.root, api=self.root / "api")
        args = SimpleNamespace(phase=phase, write=write)

        def configure(session):
            if extra:
                session.errors.append(extra)
            session.previous_tree = self.root / "prior"
            session.report.entries.append(REVIEW)

        with (patch.object(Session, "configure", configure),
              patch("proof_pipeline.inspect", return_value=(self.inventories["left"], [])),
              patch("nextest_evidence.ListOrRun.run", return_value={"case_b", "case_a"}, side_effect=error) as run):
            if repeat:
                session = Session(checkout, self.packages, selection, mode)
                self.addCleanup(session.close)
                failures = []
                for _ in range(2):
                    with self.assertRaises(Refusal) as caught:
                        session.run(phase, diagnostic_only=True)
                    failures.append(caught.exception)
                with self.assertRaises(Refusal) as strict:
                    session.run("proofs", diagnostic_only=True)
                self.assertEqual(strict.exception.code, "INV-CALL")
                return failures, run
            status = pipeline.run(checkout, args, result, self.packages, selection)
        self.assertEqual(status, 1)
        self.assertEqual(result["phases"][0]["status"], "failed")
        self.assertEqual(result["refusals"][0]["code"], "INV-CALL")
        self.assertIn(fn.call_gaps[0], result["refusals"][0]["detail"])
        self.assertEqual(result["refusals"][0]["fix"], CALL["fix"])
        self.assertIn(dict(REVIEW, label="proof-rule-change"), result["review"])
        return result, run

    def test_boundary_diagnostic_keeps_call_refusal_and_records_executed_cases(self):
        result, run = self.boundary_check()
        run.assert_called_once_with({"case_b"})
        self.assertEqual(result["qualification"], "crate-phase")
        self.assertEqual(result["phases"][0]["evidence"]["crates"], {
            "left": {"target": "boundary", "tests": ["case_a", "case_b"]},
        })

    def test_failed_boundary_run_preserves_both_diagnostics_and_no_receipt(self):
        result, run = self.boundary_check(error=Refusal("BOUNDARY-MISSING", "absent case"))
        run.assert_called_once()
        self.assertEqual([r["code"] for r in result["refusals"]], ["INV-CALL", "BOUNDARY-MISSING"])
        self.assertNotIn("evidence", result["phases"][0])

    def test_workspace_boundary_request_stays_strict(self):
        result, run = self.boundary_check(mode="comparison")
        run.assert_not_called()
        self.assertNotIn("evidence", result["phases"][0])

    def test_incomplete_compiler_record_does_not_run_boundary_tests(self):
        result, run = self.boundary_check(record=False)
        run.assert_not_called()
        self.assertNotIn("evidence", result["phases"][0])

    def test_later_decision_still_prevents_boundary_continuation(self):
        result, run = self.boundary_check(invalid=True)
        run.assert_not_called()
        self.assertNotIn("evidence", result["phases"][0])
        self.assertIn("INV-DECISION", str(result["refusals"]))

    def test_other_phases_remain_blocked(self):
        for phase in ("inventory", "proofs", "review"):
            with self.subTest(phase=phase):
                result, run = self.boundary_check(phase=phase)
                run.assert_not_called()
                self.assertNotIn("evidence", result["phases"][0])

    def test_invalid_receipt_never_counts_as_partial_success(self):
        result, run = self.boundary_check(error=Refusal("BOUNDARY-RECEIPT", "incomplete events"))
        run.assert_called_once_with({"case_b"})
        self.assertEqual([r["code"] for r in result["refusals"]], ["INV-CALL", "BOUNDARY-RECEIPT"])
        self.assertNotIn("evidence", result["phases"][0])

    def test_count_refusal_preserves_call_error_and_complete_boundary_evidence(self):
        count = Refusal("INV-COUNT", "left: open functions increased from 1 to 2")
        result, run = self.boundary_check(extra=count)
        run.assert_called_once_with({"case_b"})
        self.assertEqual(result["refusals"][1], diagnostic(count))
        self.assertEqual(result["phases"][0]["evidence"]["crates"]["left"]["tests"], ["case_a", "case_b"])

    def test_unavailable_registration_still_blocks_boundary_evidence(self):
        missing = Refusal("ACCEPT-ENTRY", "missing entry")
        result, run = self.boundary_check(extra=missing)
        run.assert_not_called()
        self.assertEqual(result["refusals"][1], diagnostic(missing))
        self.assertNotIn("evidence", result["phases"][0])

    def test_repeated_boundary_diagnostics_preserve_all_refusals_and_rerun_cases(self):
        count = Refusal("INV-COUNT", "left: open functions increased from 1 to 2")
        failures, run = self.boundary_check(extra=count, repeat=True)
        self.assertEqual(run.call_count, 2)
        for failure in failures:
            self.assertEqual(failure.code, "INV-CALL")
            self.assertEqual(failure.fields["additional_refusals"], [diagnostic(count)])
            self.assertIn("boundary_report", failure.fields)
        self.assertEqual(failures[0].fields, failures[1].fields)

    def test_second_boundary_failure_keeps_no_earlier_receipt(self):
        missing = Refusal("BOUNDARY-RECEIPT", "missing result")
        failures, run = self.boundary_check(error=[{"case_a", "case_b"}, missing], repeat=True)
        self.assertEqual(run.call_count, 2)
        self.assertTrue(failures[0].fields["boundary_report"])
        self.assertIsNone(failures[1].fields["boundary_report"])
        self.assertEqual(failures[1].fields["additional_refusals"], [diagnostic(missing)])

    def test_write_session_cannot_collect_partial_boundary_evidence(self):
        result, run = self.boundary_check(write=True)
        run.assert_not_called()
        self.assertNotIn("evidence", result["phases"][0])
