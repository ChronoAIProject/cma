"""Review a removed case when a declared Cargo test target is renamed."""
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from context import Checkout
from proof_pipeline import Session
from refusals import Refusal
from scope import Selection

PACKAGE = "braid-counter"


def registration(target):
    return {"boundary-test": f"cargo nextest run -p {PACKAGE} --test {target} --locked"}


def cargo_target(target, path):
    return {"name": target, "kind": ["test"], "src_path": str(path)}


class RenamedTargetReviewTests(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.base = root / "tree"
        head = root / "head"
        self.old_path = "api/crates/plait/old-calls/outline.rs"
        self.old = cargo_target("border", self.base / self.old_path)
        self.new = cargo_target("edge", head / "api/crates/twist/fixture/edge.rs")
        checkout = Checkout(head / ".agents/skills/verify")
        selection = Selection("fixture-tree", "fixture-head", [], [PACKAGE], [PACKAGE], [], False, "fixture")
        self.session = Session(checkout, {PACKAGE: {"targets": [self.new]}}, selection, "crate-comparison")
        self.addCleanup(self.session.close)
        self.session.previous_tree = self.base
        self.session.prepared[PACKAGE] = SimpleNamespace(rows=[{"boundary": "common_case"}], claims={})
        self.session.old_members[PACKAGE] = {"targets": [self.old]}
        self.session.old_registry[PACKAGE] = registration("border")
        self.session.current_registry[PACKAGE] = registration("edge")

    def test_removed_case_uses_old_registered_target(self):
        self.compare_targets("border")

    def test_first_registration_keeps_previous_default_cases(self):
        del self.session.old_registry[PACKAGE]
        self.old["name"] = "boundary"
        self.compare_targets("boundary")

    def test_first_registration_keeps_previous_custom_cases(self):
        del self.session.old_registry[PACKAGE]
        self.old["name"] = "edge"
        self.compare_targets("edge")

    def compare_targets(self, previous):
        def cases(run, manifest, base):
            self.assertEqual((run.package, run.target, manifest, base),
                             (PACKAGE, previous, self.base / "api/Cargo.toml", "fixture-tree"))
            return {"common_case", "retired_case"}

        def passing(run, expected):
            self.assertEqual((run.package, run.target, expected), (PACKAGE, "edge", {"common_case"}))
            return {"common_case"}

        with (patch("nextest_evidence.ListOrRun.list", autospec=True, side_effect=cases) as listing,
              patch("nextest_evidence.ListOrRun.run", autospec=True, side_effect=passing)):
            result = self.session.boundary_tests()
        listing.assert_called_once()
        self.assertEqual(result["crates"], {PACKAGE: {"target": "edge", "tests": ["common_case"]}})
        entry, = result["review"]
        self.assertEqual((entry["code"], entry["crate"], entry["function"], entry["file"]),
                         ("RULE-BOUNDARY", PACKAGE, "retired_case", self.old_path))

    def test_existing_destination_and_previous_suite_keep_their_own_paths(self):
        other = "api/crates/plait/checks/extra.rs"
        self.session.old_members[PACKAGE]["targets"].append(cargo_target("edge", self.base / other))

        def cases(run, manifest, base):
            return {"common_case", run.target + "_case"}

        with (patch("nextest_evidence.ListOrRun.list", autospec=True, side_effect=cases),
              patch("nextest_evidence.ListOrRun.run", return_value={"common_case"})):
            result = self.session.boundary_tests()
        self.assertEqual([(e["function"], e["file"]) for e in result["review"]],
                         [("border_case", self.old_path), ("edge_case", other)])

    def test_removed_default_suite_cannot_be_skipped_in_comparison(self):
        self.session.mode = "comparison"
        self.session.current_registry.clear()
        self.session.old_registry.clear()
        self.session.prepared[PACKAGE].rows.clear()
        self.old["name"] = "boundary"
        with self.assertRaises(Refusal) as error:
            self.session.boundary_tests()
        self.assertEqual(error.exception.code, "BOUNDARY-MISSING")

    def test_still_refuses_missing_candidate_registration(self):
        self.session.current_registry[PACKAGE] = registration("missing")
        with self.assertRaises(Refusal) as error:
            self.session.boundary_tests()
        self.assertEqual(error.exception.code, "BOUNDARY-MISSING")
