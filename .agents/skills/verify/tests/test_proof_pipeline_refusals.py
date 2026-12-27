"""Exercise refusal reporting with isolated compiler inventories."""

from contextlib import redirect_stderr, redirect_stdout
from dataclasses import asdict
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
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
