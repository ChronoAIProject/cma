"""Check review inputs against the functions and boundary tests actually run."""

import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from context import Checkout
from proof_pipeline import Session
from refusals import Refusal


class ReviewInputs(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.path = Path(work.name) / "review.json"
        self.session = Session.__new__(Session)
        self.session.selection = SimpleNamespace(crates=["sample"], head="b" * 40)
        self.session.checkout = Checkout(self.path.parent / "work/.agents/skills/cma-crate-change")
        self.session.checkout.root.mkdir()
        self.session.checkout.git("init", "-q")
        self.session.prepared = {"sample": SimpleNamespace(
            inventory=SimpleNamespace(functions={"choose": object(), "read": object()}),
            rows=[{"function": "choose", "boundary": "choice::tie"},
                  {"function": "read", "boundary": "choice::read"}],
            claims={}, directory=Path(work.name))}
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

    def test_review_refuses_an_untracked_file(self):
        self.execute()
        (self.session.checkout.root / "extra.rs").write_text("// untracked")
        self.refused()

    def test_clean_review_does_not_create_a_shared_index(self):
        self.execute()
        checkout = self.session.checkout
        source = checkout.root / "source.rs"
        source.write_text("pub const VALUE: u8 = 7;\n")
        checkout.git("add", "--", source.name)
        checkout.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                     "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                     "commit", "-s", "-qm", "Set review fixture")
        self.review["revision"] = self.session.selection.head = checkout.revision("HEAD")
        checkout.git("config", "core.splitIndex", "true")
        stat = source.stat()
        os.utime(source, ns=(stat.st_atime_ns, stat.st_mtime_ns - 5_000_000_000))
        git_dir = checkout.root / ".git"
        before = {p.name: (p.read_bytes(), p.stat().st_mtime_ns)
                  for p in git_dir.glob("*index*") if p.is_file()}
        self.assertEqual(self.check()["hand_edits"], 1)
        after = {p.name: (p.read_bytes(), p.stat().st_mtime_ns)
                 for p in git_dir.glob("*index*") if p.is_file()}
        self.assertEqual(after, before)

    def test_matching_receipt(self):
        self.execute()
        self.assertEqual(self.check()["hand_edits"], 1)

    def test_accepted_model_list_must_match_registered_coverage(self):
        self.session.current_registry = {"sample": {"proved": "0", "models": "-"}}
        self.session.prepared["sample"].rows = []
        model = SimpleNamespace(id="example")
        with (patch("model_inputs.read_registry", return_value={"example": model}),
              patch("model_drift.load_coverage", return_value=({"crates": ["sample"]}, {}))):
            with self.assertRaisesRegex(Refusal, "expected model list example") as raised:
                self.session.acceptance_counts()
            self.assertEqual(raised.exception.code, "ACCEPT-MODELS")
            self.session.current_registry["sample"]["models"] = "example"
            self.session.acceptance_counts()

    def test_accepted_crate_reports_missing_model_coverage(self):
        self.session.current_registry = {"sample": {"proved": "0", "models": "example"}}
        model = SimpleNamespace(id="example", coverage=Path("models/example/coverage.json"))
        with patch("model_inputs.read_registry", return_value={model.id: model}):
            with self.assertRaisesRegex(Refusal, "example: missing models/example/coverage.json") as raised:
                self.session.acceptance_counts()
        self.assertEqual(raised.exception.code, "MODEL-INPUT")

    def test_ambiguous_or_malformed_review_cannot_supply_evidence(self):
        self.execute()
        review = json.dumps(self.review)
        for text in (
            '{"revision": "other", ' + review[1:],
            '{"hand_edits": [], ' + review[1:],
            review.replace('"caught"', '"missed", "outcome": "caught"'),
            review.replace('"test":', r'"t\u0065st": "other", "test":'),
            '{"extra": NaN, ' + review[1:],
            '{"extra": Infinity, ' + review[1:],
            '{"extra": -Infinity, ' + review[1:],
            '{"extra": 1e400, ' + review[1:],
            '{"extra": -1e400, ' + review[1:],
            '{"extra": ' + "5" * 5000 + ", " + review[1:],
            review.replace('"independent"', r'"\ud800"'),
            review[:-1],
            "[" * 2000 + "]" * 2000,
        ):
            with self.subTest(text=text[:80]):
                self.path.write_text(text, encoding="utf-8")
                with self.assertRaises(Refusal) as raised:
                    self.session.acceptance_review(self.path)
                self.assertEqual(raised.exception.code, "ACCEPT-REVIEW")

    def test_review_requires_utf8(self):
        self.execute()
        for raw in (b'{"reviewer": "\xff"}', b"\xef\xbb\xbf" + json.dumps(self.review).encode("utf-8")):
            self.path.write_bytes(raw)
            with self.assertRaises(Refusal) as raised:
                self.session.acceptance_review(self.path)
            self.assertEqual(raised.exception.code, "ACCEPT-REVIEW")
        for missing in (None, self.path.with_name("absent.json"), self.path.parent):
            with self.assertRaises(Refusal) as raised:
                self.session.acceptance_review(missing)
            self.assertEqual(raised.exception.code, "ACCEPT-REVIEW")
        for reviewer in ("", "   ", None):
            self.review["reviewer"] = reviewer
            self.refused()
        del self.review["reviewer"]
        self.refused()
        for reviewer in ("Réviseur", "审查员", "😀 Reviewer"):
            self.review["reviewer"] = reviewer
            self.path.write_text(json.dumps(self.review, ensure_ascii=False), encoding="utf-8")
            self.assertEqual(self.session.acceptance_review(self.path)["hand_edits"], 1)
        self.path.write_text(json.dumps(self.review, ensure_ascii=True), encoding="utf-8")
        self.assertEqual(self.session.acceptance_review(self.path)["hand_edits"], 1)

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

    def test_unrelated_passing_case_is_not_a_witness(self):
        self.execute()
        self.session.boundary_results["sample"]["tests"].append("choice::read")
        self.row["test"] = "choice::read"
        self.refused()

    def test_unlinked_function_requires_a_boundary_case(self):
        self.execute()
        self.session.prepared["sample"].rows[0]["boundary"] = ""
        self.refused()

    def test_an_extra_registered_assertion_can_link_the_case(self):
        self.execute()
        item = self.session.prepared["sample"]
        item.rows[0]["boundary"] = "choice::other"
        item.claims["tie"] = SimpleNamespace(owner="choose", test="choice::tie")
        self.assertEqual(self.check()["hand_edits"], 1)

    def test_duplicate_edit_is_not_counted_twice(self):
        self.execute()
        self.review["hand_edits"].append(dict(self.row, description="  Reverse  a tie  "))
        self.refused()

    def test_different_edits_can_fail_the_same_case(self):
        self.execute()
        self.review["hand_edits"].append(dict(self.row, description="Skip a tie"))
        self.assertEqual(self.check()["hand_edits"], 2)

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
