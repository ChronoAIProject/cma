"""Check review inputs against the functions and boundary tests actually run."""

import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from proof_pipeline import Session
from refusals import Refusal


class ReviewInputs(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.path = Path(work.name) / "review.json"
        self.session = Session.__new__(Session)
        self.session.selection = SimpleNamespace(crates=["sample"], head="b" * 40)
        self.session.checkout = SimpleNamespace(git=lambda *args: SimpleNamespace(stdout=""))
        self.session.prepared = {"sample": SimpleNamespace(
            inventory=SimpleNamespace(functions={"choose": object(), "read": object()}),
            rows=[], claims={}, directory=Path(work.name))}
        self.session.packages = {"sample": {"targets": [{"kind": ["test"], "name": "boundary"}]}}
        self.session.mode = "acceptance"
        self.session.current_registry = {}
        self.session.boundary_results = {}
        self.session.old_registry = {}
        self.session.old_members = {}
        self.session.report = SimpleNamespace(tests=lambda *args: None, entries=[])
        self.session.mutation_results = {"sample": {"unmatched_functions": ["choose"]}}
        self.row = dict(function="choose", test="choice::tie", outcome="caught", description="Reverse a tie")
        self.review = dict(schema=1, crate="sample", revision="b" * 40, reviewer="independent",
                           hand_edits=[self.row])

    def execute(self):
        with patch("nextest_evidence.ListOrRun.run", return_value={"choice::tie"}):
            self.session.boundary_tests()

    def check(self):
        self.path.write_text(json.dumps(self.review), encoding="utf-8")
        return self.session.acceptance_review(self.path)

    def refused(self):
        with self.assertRaises(Refusal) as raised:
            self.check()
        self.assertEqual(raised.exception.code, "ACCEPT-REVIEW")

    def test_matching_receipt(self):
        self.execute()
        self.assertEqual(self.check()["hand_edits"], 1)

    def test_absent_execution(self):
        self.refused()

    def test_wrong_or_missing_test(self):
        self.execute()
        for test in ("other::tie", " ", True, ["choice::tie"], None):
            with self.subTest(test=test):
                self.row["test"] = test
                self.refused()

    def test_unknown_function_in_additional_edit(self):
        self.execute()
        self.review["hand_edits"].append(dict(self.row, function="nonexistent"))
        self.refused()

    def test_missing_unrepresented_function(self):
        self.execute()
        self.row["function"] = "read"
        self.refused()

    def test_malformed_edit(self):
        self.execute()
        for description in (" ", 2, {}, ["reason"]):
            with self.subTest(description=description):
                self.row["description"] = description
                self.refused()

    def test_stale_revision(self):
        self.execute()
        self.review["revision"] = "a" * 40
        self.refused()

    def test_boundary_required_at_acceptance(self):
        self.session.packages["sample"]["targets"] = []
        with self.assertRaises(Refusal) as raised:
            self.execute()
        self.assertEqual(raised.exception.code, "BOUNDARY-MISSING")
