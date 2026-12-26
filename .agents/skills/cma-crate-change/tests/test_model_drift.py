"""Check model drift across import, local check, push and acceptance scopes."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import model_drift
from model_inputs import REGISTRY


class ModelDriftTests(unittest.TestCase):
    source = Path("api/crates/worker/src/lib.rs")
    folder = Path("api/tests/integration/models/worker-lease")
    coverage = folder / "coverage.json"
    model = "worker-lease"
    anchor = {"text": "true", "function": "guard", "occurrences": 1}
    intact = "fn guard() -> bool {\n    true\n}\n"
    pin = "1" * 40
    base = "2" * 40

    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.write(self.source, self.intact)
        self.observed = set()
        self.source_diff = set()
        self.prior = {}
        cases = self.folder / "cases.json"
        entry = self.folder / "model/WorkerLease.tla"
        self.registration = {
            "version": 1,
            "models": {self.model: {
                "owner": "worker", "anchor_match": "line-count",
                "coverage": str(self.coverage), "cases": str(cases), "entry": str(entry),
                "heap_mib": 768, "workers": 1, "timeout_seconds": 30,
            }},
        }
        self.cover = {"root": "api/crates", "sync_commit": self.pin, "crates": ["worker"],
                      "covers": [{"file": "worker/src/lib.rs", "functions": ["guard"],
                                  "anchors": [dict(self.anchor), {"text": "fn guard() -> bool {",
                                                                 "occurrences": 1}]}]}
        self.write_json(REGISTRY, self.registration)
        self.write_json(self.coverage, self.cover)
        self.write_json(cases, {"version": 1, "constants": {}, "cases": [
            {"id": "base/check", "specification": "Spec", "invariants": ["Safe"], "expected": None},
        ]})
        self.write(entry, "---- MODULE WorkerLease ----\n====\n")
        self.model_paths = (REGISTRY, self.coverage, cases, entry)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def write_json(self, name, value):
        self.write(name, json.dumps(value))

    def snapshot_models(self):
        self.prior = {key: (self.root / row["coverage"]).read_text()
                      for key, row in self.registration["models"].items()}

    def plan(self, base=None, **options):
        def prior_record(root, command, ref):
            self.assertEqual(command, "show")
            return self.prior[Path(ref).parent.name]

        def tracked(root, ref, paths):
            if paths == (model_drift.MODEL_DIR,):
                return {row["coverage"] for key, row in self.registration["models"].items() if key in self.prior}
            return {str(self.source)}

        with (patch.object(model_drift, "commit", side_effect=lambda root, ref: ref),
              patch.object(model_drift, "changes_since", return_value=(base, self.observed)),
              patch.object(model_drift, "previous_models", return_value=set(self.prior) if base else set()),
              patch.object(model_drift, "git", side_effect=prior_record),
              patch.object(model_drift, "diff", return_value=self.source_diff),
              patch.object(model_drift, "tracked", side_effect=tracked),
              patch.object(model_drift, "ancestor", return_value=True)):
            return model_drift.plan_models(self.root, base=base, **options)

    def codes(self, plan):
        return {row["code"] for row in plan["refusals"]}

    def drift_source(self):
        self.write(self.source, self.intact + "// source revision changed\n")
        self.source_diff.add(str(self.source))

    def test_initial_import_refuses_pinned_source_drift(self):
        self.drift_source()
        self.observed = {str(path) for path in self.model_paths}
        report = self.plan(self.base)
        self.assertEqual(report["selected"], [self.model])
        self.assertEqual(report["source"][0]["status"], "drift")
        self.assertEqual(self.codes(report), {"MODEL_SOURCE_DRIFT"})
        self.assertEqual(report["refusals"][0]["files"], [str(self.source)])

    def test_branch_and_isolated_acceptance_refuse_existing_drift(self):
        self.snapshot_models()
        self.drift_source()
        base = self.base
        for options in ({"force_all": True}, {"changed_crates": ["worker"]},
                        {"changed_crates": ["worker"], "base": None}):
            with self.subTest(options=options):
                report = self.plan(**{"base": base, **options})
                self.assertEqual(report["selected"], [self.model])
                self.assertEqual(self.codes(report), {"MODEL_SOURCE_DRIFT"})
        unrelated = self.plan(base, changed_crates=["unrelated"])
        self.assertEqual(unrelated["selected"], [])
        self.assertEqual(unrelated["source"][0]["status"], "drift")
        self.assertEqual(unrelated["refusals"], [])

    def test_narrowed_scope_cannot_hide_watched_edits(self):
        self.snapshot_models()
        self.drift_source()
        self.observed = {str(self.source)}
        report = self.plan(self.base, changed_paths=[], changed_crates=["unrelated"])
        self.assertEqual(report["selected"], [])
        self.assertEqual(self.codes(report), {"MODEL_SOURCE_DRIFT", "MODEL_SOURCE_REFRESH_REQUIRED"})

    def test_changed_registration_and_shared_tool_select_with_narrowed_paths(self):
        self.snapshot_models()
        self.drift_source()
        base = self.base
        self.registration["models"][self.model]["timeout_seconds"] = 31
        self.write_json(REGISTRY, self.registration)
        self.observed = {str(REGISTRY)}
        report = self.plan(base, changed_paths=[])
        self.assertEqual(report["selected"], [self.model])
        self.assertEqual(self.codes(report), {"MODEL_SOURCE_DRIFT"})
        for path in ("api/formal/audit.py", ".agents/skills/cma-crate-change/lib/models.py"):
            with self.subTest(path=path):
                self.assertEqual(self.plan(base, changed_paths=[path])["selected"], [self.model])

    def test_removed_registration_is_a_refusal(self):
        sibling = "other-lease"
        other = self.folder.parent / sibling
        for name in ("coverage.json", "cases.json", "model/WorkerLease.tla"):
            self.write(other / name, (self.root / self.folder / name).read_text())
        self.registration["models"][sibling] = {
            **self.registration["models"][self.model],
            "coverage": str(other / "coverage.json"), "cases": str(other / "cases.json"),
            "entry": str(other / "model/WorkerLease.tla"),
        }
        self.write_json(REGISTRY, self.registration)
        self.snapshot_models()
        del self.registration["models"][self.model]
        self.write_json(REGISTRY, self.registration)
        self.observed = {str(REGISTRY)}
        self.observed = {str(REGISTRY)}
        report = self.plan(self.base, changed_paths=[])
        self.assertIn({"code": "MODEL_REGISTRATION_REMOVED", "model": self.model}, report["refusals"])

    def test_malformed_anchors_are_rejected(self):
        malformed = (
            None, [],
            [None], [{"text": ""}], [{"text": "true"}],
            [{"text": "true", "occurrences": False}],
            [{"text": "true", "occurrences": "1"}],
            [{"text": "true", "occurrences": 0}],
        )
        for anchors in malformed:
            with self.subTest(anchors=anchors):
                self.cover["covers"][0]["anchors"] = anchors
                self.write_json(self.coverage, self.cover)
                with self.assertRaisesRegex(ValueError, "Invalid anchors"):
                    self.plan(self.pin, force_all=True)
        for mode in ("function-line", "function-span"):
            with self.subTest(mode=mode):
                self.cover["covers"][0]["anchors"] = [{"text": "true", "function": []}]
                self.registration["models"][self.model]["anchor_match"] = mode
                self.write_json(REGISTRY, self.registration)
                self.write_json(self.coverage, self.cover)
                with self.assertRaisesRegex(ValueError, "Invalid anchors"):
                    self.plan(self.pin, force_all=True)

    def test_removed_or_replaced_anchor_needs_source_review(self):
        self.snapshot_models()
        base = self.base
        self.observed = {str(self.coverage)}
        anchors = list(self.cover["covers"][0]["anchors"])
        for edited in (anchors[1:], [{**anchors[0], "text": "fn guard() -> bool {"}, anchors[1]]):
            with self.subTest(anchors=edited):
                self.cover["covers"][0]["anchors"] = edited
                self.write_json(self.coverage, self.cover)
                report = self.plan(base, changed_paths=[])
                self.assertEqual(self.codes(report), {"MODEL_SOURCE_REFRESH_REQUIRED"})
                self.assertEqual(report["refusals"][0]["files"], [str(self.source)])
        self.cover["covers"][0]["anchors"] = [*reversed(anchors), {"text": "}", "occurrences": 1}]
        self.write_json(self.coverage, self.cover)
        self.assertEqual(self.plan(base)["refusals"], [])

    def test_anchor_removed_from_source_refuses_even_without_selection(self):
        self.snapshot_models()
        self.write(self.source, self.intact.replace("true", "false"))
        self.source_diff = {str(self.source)}
        report = self.plan(self.base, changed_paths=[])
        self.assertEqual(report["selected"], [])
        self.assertEqual(report["source"][0]["status"], "missing")
        self.assertEqual(self.codes(report), {"MODEL_SOURCE_ANCHOR_MISSING"})

    def test_matching_selected_model_can_run(self):
        self.snapshot_models()
        report = self.plan(self.base, force_all=True)
        self.assertEqual(report["selected"], [self.model])
        self.assertEqual(report["source"][0]["status"], "match")
        self.assertEqual(report["refusals"], [])
