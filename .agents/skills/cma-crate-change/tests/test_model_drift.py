"""Check model drift across import, local check, push and acceptance scopes."""

from contextlib import contextmanager
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import model_drift
from model_inputs import REGISTRY
import models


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

    @contextmanager
    def history(self, base):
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
            yield

    def plan(self, base=None, **options):
        with self.history(base):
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

    def test_acceptance_excludes_unrelated_execution_but_checks_source_drift(self):
        self.snapshot_models()
        self.drift_source()
        tool = ".agents/skills/cma-crate-change/lib/tlc.py"
        checkout = SimpleNamespace(root=self.root)
        for paths, observed, codes in (
            (["api/crates/worker/src/helper.rs"], set(), []),
            ([tool], {tool}, ["MODEL_SOURCE_DRIFT"]),
            ([str(self.source)], set(), ["MODEL_SOURCE_DRIFT", "MODEL_SOURCE_REFRESH_REQUIRED"]),
        ):
            with self.subTest(paths=paths, observed=observed):
                self.observed = observed
                selection = SimpleNamespace(base=self.base, head=self.base, paths=paths,
                                            crates=["unrelated"], full=True)
                with self.history(self.base):
                    checks, source, refusals = models.selection(checkout, selection, "acceptance")
                self.assertEqual(checks, [])
                self.assertEqual(source[0]["status"], "drift")
                self.assertEqual([refusal["code"] for refusal in refusals], codes)

    def test_acceptance_validates_edited_model_outside_the_named_crate(self):
        self.snapshot_models()
        cases = self.folder / "cases.json"
        self.write(cases, "[]")
        self.observed = {str(cases)}
        with self.assertRaisesRegex(ValueError, "schema version"):
            self.plan(self.base, changed_crates=["unrelated"], select_crates_only=True)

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

    def test_preexisting_unmoved_pin_outside_history_is_refused(self):
        self.snapshot_models()
        for options in ({"force_all": True}, {"changed_crates": ["unrelated"]}):
            with self.subTest(options=options):
                with (patch.object(model_drift, "commit", side_effect=lambda root, ref: ref),
                      patch.object(model_drift, "changes_since", return_value=(self.base, set())),
                      patch.object(model_drift, "previous_models", return_value={self.model}),
                      patch.object(model_drift, "git", side_effect=lambda r, c, ref: self.prior[Path(ref).parent.name]),
                      patch.object(model_drift, "diff", return_value=set()),
                      patch.object(model_drift, "tracked", return_value={str(self.coverage), str(self.source)}),
                      patch.object(model_drift, "ancestor", return_value=False)):
                    report = model_drift.plan_models(self.root, base=self.base, **options)
                self.assertIn({"code": "MODEL_SOURCE_PIN_OUTSIDE_HISTORY", "model": self.model}, report["refusals"])

    def test_read_coverage_rejects_malformed_shapes_paths_and_fields(self):
        valid_base = {
            "root": "api/crates",
            "sync_commit": self.pin,
            "crates": ["worker"],
            "covers": [{
                "file": "worker/src/lib.rs",
                "functions": ["guard"],
                "anchors": [{"text": "true", "function": "guard", "occurrences": 1,
                             "line": 2, "guard": "G_Guard", "model": "GuardStep",
                             "also_models": ["ExtraStep"]}],
                "model": ["GuardStep"],
            }],
            "writers": {"worker/src/writer.rs": ["write_state"]},
        }
        record, files = model_drift.read_coverage(json.dumps(valid_base), "line-count")
        self.assertEqual(record["crates"], ["worker"])
        self.assertEqual(set(files), {"api/crates/worker/src/lib.rs", "api/crates/worker/src/writer.rs"})

        raw_bad = [
            "[]",
            "null",
            "123",
            '{"root":"api/crates","root":"api/crates","sync_commit":"' + self.pin + '","crates":["worker"],"covers":[]}',
        ]
        for raw in raw_bad:
            with self.subTest(raw=raw):
                with self.assertRaises(ValueError):
                    model_drift.read_coverage(raw)

        bad_docs = [
            {**valid_base, "extra": 1},
            {**valid_base, "sync_commit": 123},
            {**valid_base, "sync_commit": "A" * 40},
            {**valid_base, "covers": []},
            {**valid_base, "covers": None},
            {**valid_base, "covers": [None]},
            {**valid_base, "writers": None},
            {**valid_base, "writers": []},
            {**valid_base, "crates": "worker"},
            {**valid_base, "covers": [{**valid_base["covers"][0], "unknown": True}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "model": []}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "model": [" "]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "file": 42}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "file": ["worker/src/lib.rs"]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "file": "worker/./src/lib.rs"}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "file": "worker//src/lib.rs"}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "file": "worker/.rs"}]},
            {**valid_base, "writers": {"worker/./src/lib.rs": ["other"]}},
            {**valid_base, "writers": {"worker//src/writer.rs": ["other"]}},
            {**valid_base, "writers": {"worker/src/writer.rs": ["   "]}},
            {**valid_base, "writers": {"worker/src/writer.rs": ["dup", "dup"]}},
            {**valid_base, "covers": [{**valid_base["covers"][0], "functions": ["guard", "guard"]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "anchors": [{"text": "true", "extra": 1}]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "anchors": [{"text": "true", "occurrences": True}]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "anchors": [{"text": "true", "occurrences": 0}]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "anchors": [{"text": "true", "line": 0}]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "anchors": [{"text": "true", "line": False}]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "anchors": [{"text": "true", "guard": " "}]}]},
            {**valid_base, "covers": [{**valid_base["covers"][0], "anchors": [{"text": "true", "also_models": []}]}]},
        ]
        for idx, doc in enumerate(bad_docs):
            with self.subTest(idx=idx):
                with self.assertRaises(ValueError):
                    model_drift.read_coverage(json.dumps(doc))

    def test_previous_models_rejects_malformed_base_registry(self):
        for bad_reg in ('{"version": 1, "models": []}', '{"version": 1, "models": {}, "extra": 1}'):
            with self.subTest(bad_reg=bad_reg):
                with (patch.object(model_drift, "tracked", side_effect=[set(), {str(REGISTRY)}]),
                      patch.object(model_drift, "git", return_value=bad_reg)):
                    with self.assertRaises(ValueError):
                        model_drift.previous_models(self.root, self.base)
