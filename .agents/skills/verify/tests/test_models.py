"""Regression tests for model schema validation, selection, diagnostics and TLC verdicts."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import cli
from context import Checkout
import legacy_models
import model_drift
import model_inputs
import models
import pipeline
from proof_pipeline import Session
from refusals import Refusal
import scope
import tlc

SKILL_SRC = Path(__file__).resolve().parents[1]
GIT_AUTHOR = [
    "-c", "user.name=Fixture",
    "-c", "user.email=fixture@example.invalid",
    "-c", "commit.gpgSign=false",
]


def git(root, *args):
    proc = subprocess.run(
        ["git", "-C", str(root), *args],
        capture_output=True, text=True, check=True, timeout=30,
    )
    return proc.stdout.strip()


def write_text(root, rel, text):
    path = Path(root) / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def write_json(root, rel, value):
    return write_text(root, rel, json.dumps(value, indent=2) + "\n")


def commit_fixture(root, message):
    changed = git(root, "ls-files", "--modified", "--deleted", "--others", "--exclude-standard", "-z")
    git(root, "add", "--", *sorted(set(changed.split("\0")) - {""}))
    git(root, *GIT_AUTHOR, "commit", "-s", "-qm", message)
    return git(root, "rev-parse", "HEAD")


def synthetic_entry(model_id, owner, anchor_match="normalized-span", **extra):
    folder = f"api/tests/integration/models/{model_id}"
    module = "".join(part.capitalize() for part in model_id.split("-"))
    entry = {
        "owner": owner,
        "coverage": f"{folder}/coverage.json",
        "cases": f"{folder}/cases.json",
        "entry": f"{folder}/model/{module}.tla",
        "anchor_match": anchor_match,
        "heap_mib": 512,
        "workers": 1,
        "timeout_seconds": 30,
    }
    entry.update(extra)
    return entry


def synthetic_cases(include_deep=True, include_variant=True):
    cases = [{
        "id": "base/nominal",
        "specification": "Spec",
        "check_deadlock": "FALSE",
        "constants": {},
        "invariants": ["InvSafe"],
        "properties": ["PropLive"],
        "expected": None,
    }]
    if include_variant:
        cases.append({
            "id": "break/guard-off",
            "specification": "Spec",
            "check_deadlock": "FALSE",
            "variants": ["GuardOn"],
            "control": "base/nominal",
            "constants": {"GuardOn": "FALSE"},
            "invariants": ["InvSafe"],
            "properties": ["PropLive"],
            "expected": "InvSafe",
        })
    if include_deep:
        cases.append({
            "id": "deep/extended",
            "specification": "Spec",
            "check_deadlock": "FALSE",
            "deep": True,
            "constants": {"MaxSteps": "4"},
            "invariants": ["InvSafe"],
            "properties": ["PropLive"],
            "expected": None,
        })
    return {
        "version": 1,
        "constants": {"GuardOn": "TRUE", "MaxSteps": "2"},
        "cases": cases,
    }


def fake_packages(root, spec_map):
    root = Path(root).resolve()
    packages = {}
    for name, deps in spec_map.items():
        crate_dir = root / "api/crates" / name
        packages[name] = {
            "id": f"{name} 0.1.0",
            "name": name,
            "manifest_path": str(crate_dir / "Cargo.toml"),
            "dependencies": [
                {"name": dep, "path": str(root / "api/crates" / dep), "kind": None}
                for dep in deps
            ],
            "targets": [
                {"name": name, "kind": ["lib"], "src_path": str(crate_dir / "src/lib.rs")},
                {"name": "boundary", "kind": ["test"], "src_path": str(crate_dir / "tests/boundary.rs")},
            ],
            "features": {},
        }
    return packages


class ModelInputsValidationTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory(prefix="cma-model-inputs-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()

    def write_model(self, entry, cases_obj):
        write_json(self.root, model_inputs.REGISTRY, {
            "version": 1, "models": {"demo": entry},
        })
        write_text(self.root, entry["entry"], "---- MODULE Demo ----\n====\n")
        write_json(self.root, entry["cases"], cases_obj)
        return model_inputs.read_registry(self.root)["demo"]

    def test_parse_data_rejects_non_object_duplicate_keys_and_non_int_version(self):
        for payload in (
            "[]",
            "null",
            "1",
            '"text"',
            "true",
            '{"version": true, "models": {}}',
            '{"version": 1.0, "models": {}}',
            '{"version": "1", "models": {}}',
            '{"version": 2, "models": {}}',
            '{"version": 1, "version": 1, "models": {}}',
            '{"models": {}}',
        ):
            with self.subTest(payload=payload):
                with self.assertRaises(ValueError):
                    model_inputs.parse_data(payload)

    def test_read_registry_rejects_bad_types_unknown_fields_and_noncanonical_paths(self):
        base = synthetic_entry("demo", "worker", variant_prefixes=["break/"], violation_prefixes=["break/"])
        for bad_doc in (
            {"version": 1, "models": []},
            {"version": 1, "models": None},
            {"version": 1, "models": {}, "extra": 1},
            {"version": 1, "models": {"demo": None}},
            {"version": 1, "models": {"demo": []}},
        ):
            write_json(self.root, model_inputs.REGISTRY, bad_doc)
            with self.subTest(bad_doc=bad_doc):
                with self.assertRaises(ValueError):
                    model_inputs.read_registry(self.root)

        mutations = (
            lambda d: d.update(extra=True),
            lambda d: d.pop("owner"),
            lambda d: d.update(owner=123),
            lambda d: d.update(coverage=None),
            lambda d: d.update(coverage="api/tests/integration/models/demo/./coverage.json"),
            lambda d: d.update(cases="api/tests/integration/models/demo//cases.json"),
            lambda d: d.update(entry="api/tests/integration/models/demo/model/./Demo.tla"),
            lambda d: d.update(entry="api/tests/integration/models/demo/model/.tla"),
            lambda d: d.update(entry="api/tests/integration/models/demo/model/123.tla"),
            lambda d: d.update(anchor_match=["normalized-span"]),
            lambda d: d.update(control_match=["exact"]),
            lambda d: d.update(workers=False),
            lambda d: d.update(heap_mib=512.0),
            lambda d: d.update(variant_prefixes="break/"),
            lambda d: d.update(violation_prefixes="break/"),
            lambda d: d.update(variant_prefixes=[""]),
            lambda d: d.update(variant_prefixes=[" break/"]),
            lambda d: d.update(variant_prefixes=["break/", "break/"]),
            lambda d: d.update(violation_prefixes=[1]),
            lambda d: d.update(broader_constants=["bad"]),
            lambda d: d.update(broader_constants=None),
            lambda d: d.update(broader_constants={"Deaths": {}}),
            lambda d: d.update(broader_constants={"Deaths": ["TRUE"]}),
            lambda d: d.update(broader_constants={"Deaths": {"FALSE": 1}}),
            lambda d: d.update(broader_constants={"Deaths": {"FALSE": "TRUE\n"}}),
            lambda d: d.update(broader_constants={"Deaths": {"FALSE": " TRUE"}}),
            lambda d: d.update(broader_constants={"bad-name": {"FALSE": "TRUE"}}),
        )
        for idx, mutate in enumerate(mutations):
            entry = dict(base)
            mutate(entry)
            write_json(self.root, model_inputs.REGISTRY, {"version": 1, "models": {"demo": entry}})
            with self.subTest(idx=idx):
                with self.assertRaises(ValueError):
                    model_inputs.read_registry(self.root)

    def test_load_cases_rejects_malformed_shapes_unknown_fields_duplicates_and_deep_only(self):
        entry = synthetic_entry("demo", "worker")
        valid_case = {
            "id": "base/nominal", "specification": "Spec",
            "invariants": ["InvSafe"], "expected": None,
        }
        bad_docs = [
            {"version": 1, "constants": {}, "cases": [valid_case], "extra": 1},
            {"version": 1, "constants": {}, "cases": {}},
            {"version": 1, "constants": {}, "cases": None},
            {"version": 1, "constants": [], "cases": [valid_case]},
            {"version": 1, "constants": {}, "cases": [None]},
            {"version": 1, "constants": {}, "cases": [[]]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "typo": 1}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "id": 123}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "specification": 123}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "check_deadlock": True}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "invariants": ["InvSafe", "InvSafe"]}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "properties": ["Prop", "Prop"]}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "properties": ["InvSafe"]}]},
            {"version": 1, "constants": {"G": "TRUE "}, "cases": [valid_case]},
            {"version": 1, "constants": {"G": "TRUE"}, "cases": [{**valid_case, "variants": ["G", "G"]}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "expected": 1}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "deep": 1}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "control": []}]},
            {"version": 1, "constants": {}, "cases": [{**valid_case, "control": "base/../bad"}]},
            # Deep-only cases file has zero routine cases.
            {"version": 1, "constants": {}, "cases": [{**valid_case, "id": "deep/only", "deep": True}]},
            # Routine variant cannot depend on a deep control.
            {"version": 1, "constants": {"G": "TRUE"}, "cases": [
                {**valid_case, "id": "deep/ctrl", "deep": True},
                {**valid_case, "id": "break/v", "variants": ["G"], "control": "deep/ctrl",
                 "constants": {"G": "FALSE"}, "expected": "InvSafe"},
            ]},
        ]
        for idx, doc in enumerate(bad_docs):
            with self.subTest(idx=idx):
                reg = self.write_model(entry, doc)
                with self.assertRaises(ValueError):
                    model_inputs.load_cases(self.root, reg)

        # Raw non-object JSON in cases.json raises ValueError.
        reg = self.write_model(entry, synthetic_cases())
        write_text(self.root, entry["cases"], "[]\n")
        with self.assertRaises(ValueError):
            model_inputs.load_cases(self.root, reg)

    def test_covering_control_requires_same_rule_kind_and_mapped_constants(self):
        cases = synthetic_cases(include_deep=False)
        cases["constants"]["Breadth"] = "FALSE"
        control = cases["cases"][0]
        variant = cases["cases"][1]
        control["constants"]["Breadth"] = "TRUE"
        entry = synthetic_entry(
            "demo", "worker", control_match="covering",
            broader_constants={"Breadth": {"FALSE": "TRUE"}},
        )
        reg = self.write_model(entry, cases)
        self.assertEqual(model_inputs.load_cases(self.root, reg)[variant["id"]].control, control["id"])
        for changes in (
            {"invariants": [], "properties": ["InvSafe", "PropLive"]},
            {"constants": {"Breadth": "OTHER"}},
            {"constants": {"Breadth": "TRUE", "MaxSteps": "4"}},
        ):
            with self.subTest(changes=changes):
                doc = {**cases, "cases": [{**control, **changes}, variant]}
                self.write_model(entry, doc)
                with self.assertRaisesRegex(ValueError, "mismatched control"):
                    model_inputs.load_cases(self.root, reg)


class RealGitModelsSelectionTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory(prefix="cma-models-git-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        git(self.root, "init", "-q")
        self.skill = self.root / ".agents/skills/verify"
        shutil.copytree(SKILL_SRC, self.skill, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
        write_json(self.root, "api/formal/product-inputs.json", {
            "build_programs": {},
            "image_packages": {"api": ["worker"]},
            "shared_paths": [],
            "test_programs": [],
        })
        write_json(self.root, "api/formal/checks.json", {
            "schema": 1, "checks": [], "requirements": [],
        })
        write_text(self.root, "api/formal/accepted.tsv",
                   "crate\tboundary-test\tproved\tmodels\n")
        write_text(self.root, "api/crates/worker/src/lib.rs",
                   "pub fn admit(flag: bool) -> bool {\n    if flag {\n        return true;\n    }\n    false\n}\n")
        write_text(self.root, "api/crates/worker/src/helper.rs", "pub fn noop() -> u8 { 1 }\n")
        write_text(self.root, "api/crates/ledger/src/lib.rs", "pub fn commit_slot(v: u8) -> u8 {\n    v + 1\n}\n")
        write_text(self.root, "api/crates/other/src/lib.rs", "pub fn unrelated() -> u8 { 0 }\n")
        self.alpha = synthetic_entry("alpha-model", "worker")
        self.beta = synthetic_entry("beta-model", "ledger")
        write_json(self.root, model_inputs.REGISTRY, {
            "version": 1, "models": {"alpha-model": self.alpha, "beta-model": self.beta},
        })
        self.checkout = Checkout(self.skill)
        self.dependencies = {"worker": ["ledger"], "ledger": [], "other": []}
        self.packages = fake_packages(self.root, self.dependencies)
        self.c1 = commit_fixture(self.root, "Base without model files")

    def add_models(self, pin_alpha, pin_beta=None):
        pin_beta = pin_beta or pin_alpha
        write_json(self.root, self.alpha["coverage"], {
            "root": "api/crates", "sync_commit": pin_alpha, "crates": ["worker"],
            "covers": [{"file": "worker/src/lib.rs", "functions": ["admit"],
                        "anchors": [{"text": "if flag { return true; }"}]}],
        })
        write_json(self.root, self.alpha["cases"], synthetic_cases())
        write_text(self.root, self.alpha["entry"], "---- MODULE AlphaModel ----\n====\n")
        write_json(self.root, self.beta["coverage"], {
            "root": "api/crates", "sync_commit": pin_beta, "crates": ["ledger"],
            "covers": [{"file": "ledger/src/lib.rs", "functions": ["commit_slot"],
                        "anchors": [{"text": "v + 1"}]}],
        })
        write_json(self.root, self.beta["cases"], synthetic_cases(include_deep=False, include_variant=False))
        write_text(self.root, self.beta["entry"], "---- MODULE BetaModel ----\n====\n")

    def run_cli_json(self, argv):
        stdout, stderr = StringIO(), StringIO()
        fake_proof = SimpleNamespace(plan=lambda *a, **kw: {"functions": [], "review": [], "refusals": []})
        fake_boundary = SimpleNamespace(
            plan=lambda *a, **kw: [],
            check=lambda *a, **kw: {"ok": True},
        )
        with (
            patch.object(Checkout, "cargo", side_effect=AssertionError("Cargo must not be called")),
            patch.object(Checkout, "metadata", return_value=self.packages),
            patch.object(scope, "previous_packages",
                         side_effect=lambda _, tree: fake_packages(tree, self.dependencies)),
            patch.object(pipeline, "module", side_effect=lambda n, c: fake_proof if n == "proof_pipeline" else fake_boundary),
            redirect_stdout(stdout), redirect_stderr(stderr),
        ):
            rc = cli.main(self.skill, [*argv, "--json"])
        return rc, json.loads(stdout.getvalue()), stderr.getvalue()

    def test_old_base_registration_without_coverage_survives_the_move(self):
        self.check_registry_move(self.skill / "data/models.json")

    def test_base_before_plugin_rename_retains_registered_models(self):
        legacy = self.root / ".agents/skills/cma-crate-change/data/models.json"
        legacy.parent.mkdir(parents=True)
        self.check_registry_move(legacy)

    def check_registry_move(self, legacy):
        registry = self.root / model_inputs.REGISTRY
        registry.rename(legacy)
        base = commit_fixture(self.root, "Register before importing model inputs")
        legacy.rename(registry)
        self.add_models(base)
        rc, doc, _ = self.run_cli_json(["plan", "--base", base])
        self.assertEqual(rc, 0, doc)
        self.assertEqual([row["id"] for row in doc["models"]], ["alpha-model", "beta-model"])
        write_json(self.root, model_inputs.REGISTRY, {"version": 1, "models": {"alpha-model": self.alpha}})
        rc, doc, _ = self.run_cli_json(["check", "--base", base, "--phase", "models"])
        self.assertEqual(rc, 1)
        self.assertEqual([r["code"] for r in doc["refusals"]], ["MODEL_REGISTRATION_REMOVED"])
        self.assertIn("beta-model", doc["refusals"][0]["detail"])

    def test_missing_workspace_inputs_cannot_use_the_old_skill_files(self):
        for name in ("product-inputs.json", "models.json", "checks.json", "accepted.tsv"):
            with self.subTest(name=name):
                current = self.root / "api/formal" / name
                legacy = self.skill / "data" / name
                current.rename(legacy)
                try:
                    if name == "accepted.tsv":
                        session = Session(self.checkout, self.packages, scope.Selection(
                            None, self.c1, [], [], [], [], True, "fixture"), "comparison")
                        with self.assertRaises(Refusal) as error:
                            session.configure()
                        self.assertEqual(error.exception.code, "ACCEPT-ENTRY")
                    else:
                        rc, doc, _ = self.run_cli_json(["plan", "--base", self.c1])
                        self.assertEqual(rc, 1, doc)
                        self.assertEqual(doc["status"], "failed")
                finally:
                    legacy.rename(current)

    def test_acceptance_with_base_isolates_uncovered_edits_and_preserves_fail_closed_gates(self):
        self.add_models(self.c1)
        c2 = commit_fixture(self.root, "Import models")

        # Uncovered edit in unrelated crate worker does not leak alpha-model into other's acceptance.
        write_text(self.root, "api/crates/worker/src/helper.rs", "pub fn noop() -> u8 { 42 }\n")
        rc, doc, _ = self.run_cli_json(["plan", "--accept", "--crate", "other", "--base", c2])
        self.assertEqual(rc, 0, doc)
        self.assertEqual(doc["selection"]["crates"], ["other"])
        self.assertEqual(doc["models"], [])
        self.assertEqual(doc["refusals"], [])

        # Accepting worker itself still selects alpha-model.
        rc, doc, _ = self.run_cli_json(["plan", "--accept", "--crate", "worker", "--base", c2])
        self.assertEqual(rc, 0, doc)
        self.assertEqual([m["id"] for m in doc["models"]], ["alpha-model"])

        # Unreviewed edit to covered file worker/src/lib.rs still fails closed during other's acceptance!
        write_text(self.root, "api/crates/worker/src/lib.rs",
                   "pub fn admit(flag: bool) -> bool {\n    // unreviewed\n    if flag {\n        return true;\n    }\n    false\n}\n")
        rc, doc, _ = self.run_cli_json(["plan", "--accept", "--crate", "other", "--base", c2])
        self.assertEqual(rc, 1)
        self.assertEqual({r["code"] for r in doc["refusals"]},
                         {"MODEL_SOURCE_DRIFT", "MODEL_SOURCE_REFRESH_REQUIRED"})

        # Removing beta-model registration still fails closed during other's acceptance!
        git(self.root, "checkout", "--", "api/crates/worker/src/lib.rs")
        write_json(self.root, model_inputs.REGISTRY, {"version": 1, "models": {"alpha-model": self.alpha}})
        rc, doc, _ = self.run_cli_json(["plan", "--accept", "--crate", "other", "--base", c2])
        self.assertEqual(rc, 1)
        self.assertIn("MODEL_REGISTRATION_REMOVED", {r["code"] for r in doc["refusals"]})

    def test_multiple_refusals_and_non_file_details_are_preserved(self):
        self.add_models(self.c1)
        c2 = commit_fixture(self.root, "Import models")

        # Covered file edit yields DRIFT + REFRESH_REQUIRED; both codes must survive models.run() and check --json.
        write_text(self.root, "api/crates/worker/src/lib.rs",
                   "pub fn admit(flag: bool) -> bool {\n    // changed\n    if flag {\n        return true;\n    }\n    false\n}\n")
        sel = scope.Selection(c2, c2, ["api/crates/worker/src/lib.rs"], ["worker"], ["worker"], [], False, "fixture")
        checks, _, failures = models.selection(self.checkout, sel, "comparison")
        self.assertEqual([f["code"] for f in failures], ["MODEL_SOURCE_DRIFT", "MODEL_SOURCE_REFRESH_REQUIRED"])
        with self.assertRaises(Refusal) as err:
            models.run(self.checkout, checks, failures)
        self.assertEqual(err.exception.code, "MODEL_SOURCE_DRIFT")
        self.assertEqual(str(err.exception), "alpha-model: api/crates/worker/src/lib.rs")
        self.assertEqual([r["code"] for r in err.exception.fields["additional_refusals"]],
                         ["MODEL_SOURCE_REFRESH_REQUIRED"])

        rc, doc, _ = self.run_cli_json(["check", "--base", c2, "--phase", "models"])
        self.assertEqual(rc, 1)
        self.assertEqual([r["code"] for r in doc["refusals"]],
                         ["MODEL_SOURCE_DRIFT", "MODEL_SOURCE_REFRESH_REQUIRED"])

        # Anchor missing and registration removed must format meaningful context, never "<model>: []".
        write_text(self.root, "api/crates/worker/src/lib.rs", "pub fn admit(flag: bool) -> bool { false }\n")
        write_json(self.root, model_inputs.REGISTRY, {"version": 1, "models": {"alpha-model": self.alpha}})
        _, _, failures = models.selection(self.checkout, sel, "comparison")
        by_code = {f["code"]: f["detail"] for f in failures}
        self.assertIn("MODEL_REGISTRATION_REMOVED", by_code)
        self.assertIn("MODEL_SOURCE_ANCHOR_MISSING", by_code)
        self.assertNotIn("[]", by_code["MODEL_REGISTRATION_REMOVED"])
        self.assertNotIn("[]", by_code["MODEL_SOURCE_ANCHOR_MISSING"])
        self.assertIn("api/crates/worker/src/lib.rs", by_code["MODEL_SOURCE_ANCHOR_MISSING"])

    def test_preexisting_side_branch_pin_refused_in_real_git(self):
        git(self.root, "checkout", "-q", "-b", "side", self.c1)
        write_text(self.root, "api/crates/other/src/lib.rs", "pub fn unrelated() -> u8 { 77 }\n")
        side_sha = commit_fixture(self.root, "Unmerged side commit")
        git(self.root, "checkout", "-q", "-")
        self.add_models(pin_alpha=side_sha, pin_beta=self.c1)
        c2 = commit_fixture(self.root, "Models with unmerged alpha pin")

        report = model_drift.plan_models(self.root, base=c2, head=c2, force_all=True)
        self.assertIn({"code": "MODEL_SOURCE_PIN_OUTSIDE_HISTORY", "model": "alpha-model"}, report["refusals"])
        sel = scope.Selection(c2, c2, [], [], [], [], True, "push")
        _, _, failures = models.selection(self.checkout, sel, "push")
        by_code = {f["code"]: f["detail"] for f in failures}
        self.assertIn(side_sha, by_code["MODEL_SOURCE_PIN_OUTSIDE_HISTORY"])

    def test_partial_missing_model_does_not_mask_removals_or_other_drift(self):
        self.add_models(self.c1)
        c2 = commit_fixture(self.root, "Import both models")

        # 1. Missing alpha cases.json + removed beta registration -> report both.
        (self.root / self.alpha["cases"]).unlink()
        write_json(self.root, model_inputs.REGISTRY, {"version": 1, "models": {"alpha-model": self.alpha}})
        sel = scope.Selection(c2, c2, [str(model_inputs.REGISTRY)], ["worker", "ledger"], ["worker", "ledger"], [], True, "fixture")
        _, _, failures = models.selection(self.checkout, sel, "comparison")
        self.assertEqual({f["code"] for f in failures}, {"MODEL-INPUT", "MODEL_REGISTRATION_REMOVED"})

        # 2. Restore beta; delete alpha coverage.json + edit beta covered file -> report both!
        git(self.root, "checkout", "--", str(model_inputs.REGISTRY), self.alpha["cases"])
        (self.root / self.alpha["coverage"]).unlink()
        write_text(self.root, "api/crates/ledger/src/lib.rs", "pub fn commit_slot(v: u8) -> u8 {\n    let x = v + 1;\n    x\n}\n")
        sel2 = scope.Selection(c2, c2, ["api/crates/ledger/src/lib.rs"], ["ledger"], ["ledger"], [], False, "fixture")
        _, _, failures2 = models.selection(self.checkout, sel2, "comparison")
        self.assertEqual({f["code"] for f in failures2},
                         {"MODEL-INPUT", "MODEL_SOURCE_DRIFT", "MODEL_SOURCE_REFRESH_REQUIRED"})

        # 3. Deleting a previously-tracked model file on a web-only change still fails closed.
        git(self.root, "checkout", "--", "api/crates/ledger/src/lib.rs")
        sel_web = scope.Selection(c2, c2, ["web/src/app.ts"], [], [], [], False, "web")
        _, _, failures_web = models.selection(self.checkout, sel_web, "comparison")
        self.assertEqual([f["code"] for f in failures_web], ["MODEL-INPUT"])

    def test_cli_returns_structured_failure_on_malformed_json_and_deep_only_cases(self):
        # Malformed models.json
        for raw in ("[]\n", '{"version": 1, "models": []}\n', '{"version": true, "models": {}}\n'):
            write_text(self.root, model_inputs.REGISTRY, raw)
            rc, doc, _ = self.run_cli_json(["plan", "--base", self.c1])
            with self.subTest(raw=raw.strip()):
                self.assertEqual(rc, 1)
                self.assertEqual(doc["status"], "failed")
                self.assertEqual(doc["refusals"][0]["code"], "INPUT-FORMAT")

        # Deep-only cases.json fails plan cleanly with INPUT-FORMAT instead of passing plan and crashing check.
        git(self.root, "checkout", "--", str(model_inputs.REGISTRY))
        self.add_models(self.c1)
        write_json(self.root, self.alpha["cases"], {
            "version": 1, "constants": {},
            "cases": [{"id": "deep/only", "specification": "Spec", "deep": True,
                       "invariants": ["InvSafe"], "expected": None}],
        })
        c2 = commit_fixture(self.root, "Deep-only cases")
        write_text(self.root, "api/crates/worker/src/helper.rs", "pub fn noop() -> u8 { 2 }\n")
        rc, doc, _ = self.run_cli_json(["plan", "--base", c2])
        self.assertEqual(rc, 1)
        self.assertEqual(doc["status"], "failed")
        self.assertEqual(doc["refusals"][0]["code"], "INPUT-FORMAT")
        self.assertIn("routine case", doc["refusals"][0]["detail"])


class TlcRunnerTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory(prefix="cma-tlc-test-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.entry = write_text(self.root, "Demo.tla", "---- MODULE Demo ----\n====\n")
        self.model = model_inputs.Registration(
            "demo", "worker", Path("c"), Path("k"), Path("e"),
            "normalized-span", 512, 1, 10, "exact", {}, (), (),
        )

    def make_stub(self, name, lines, exit_code=0):
        body = "#!/bin/sh\n" + "".join(
            f"printf '%s\\n' {shlex.quote(line)}\n" for line in (*self.startup(), *lines)
        ) + f"exit {exit_code}\n"
        stub = write_text(self.root, f"{name}.sh", body)
        stub.chmod(0o755)
        return str(stub)

    def startup(self):
        return (
            "-XX:ActiveProcessorCount=2 -XX:MaxHeapSize=536870912 -XX:+UseParallelGC",
            'openjdk version "21.0.13.1" 2000-01-01 LTS',
            "OpenJDK Runtime Environment Temurin-21.0.13.1+2 (build 21.0.13.1+2-LTS)",
            "OpenJDK 64-Bit Server VM Temurin-21.0.13.1+2 (build 21.0.13.1+2-LTS, mixed mode)",
            "TLC2 Version 2.19 of 01 January 2000 (rev: 0000000)",
            "Running breadth-first search Model-Checking with fp 1 and seed 1 with "
            "1 worker on 2 cores with 480MB heap and 64MB offheap memory [pid: 1] "
            "(Synthetic OS, Eclipse Adoptium 21.0.13.1, SyntheticFPSet, SyntheticQueue).",
        )

    def test_completed_receipt_requires_matching_startup(self):
        startup = "\n".join(self.startup()) + "\n"
        summary = "6 states generated, 3 distinct states found, 0 states left on queue.\n"
        profiles = (
            ("complete", startup, True),
            ("missing", "", False),
            ("Java feature version", startup.replace("21.0.13.1", "25.0.5.1"), False),
            ("Java build", startup.replace("+2", "+3"), False),
            ("Java vendor", startup.replace("Temurin-", "Other-"), False),
            ("TLC version", startup.replace("Version 2.19 ", "Version 2.190 "), False),
            ("seed", startup.replace("seed 1 ", "seed 10 "), False),
            ("fingerprint", startup.replace("fp 1 ", "fp 10 "), False),
            ("workers", startup.replace("1 worker ", "2 workers "), False),
            ("cores", startup.replace("2 cores ", "3 cores "), False),
            ("requested heap", startup.replace("536870912", "268435456"), False),
            ("reported heap", startup.replace("480MB heap", "513MB heap"), False),
            ("wrong mode", startup.replace("breadth-first search", "depth-first search"), False),
            ("duplicate TLC banner", startup.replace("TLC2 Version", "TLC2 Version 2.18\nTLC2 Version"), False),
            ("duplicate heap flag", startup.replace("-XX:+UseParallelGC",
                                                  "-XX:MaxHeapSize=268435456 -XX:+UseParallelGC"), False),
            ("duplicate profile", startup + self.startup()[-1] + "\n", False),
        )
        for index, (label, header, ok) in enumerate(profiles):
            for rc, expected, verdict in (
                (0, None, tlc.COMPLETE),
                (12, "Inv", "Error: Invariant Inv is violated."),
                (13, "Live", "Error: Temporal properties were violated."),
            ):
                with self.subTest(label=label, rc=rc):
                    case = model_inputs.Case("test/result", expected, False, (), None, {},
                                             {"specification": "Spec"}, ("Inv",), ("Live",))

                    def launch(command, *, stdout, **kwargs):
                        stdout.write(header + verdict + "\n" + summary)
                        return SimpleNamespace(returncode=rc)

                    with patch.object(tlc.subprocess, "run", side_effect=launch):
                        result = tlc.run("/fake/java", "/fake/tlc.jar", self.entry, self.model, case,
                                         self.root / f"profile_{index}_{rc}")
                    self.assertEqual(result.ok, ok)
                    if not ok:
                        self.assertEqual(result.status, "profile-mismatch")

    def test_profile_and_case_controls_are_checked_together(self):
        registration = synthetic_entry("demo", "worker")
        registration.update(heap_mib=512, workers=1, timeout_seconds=10)
        write_json(self.root, model_inputs.REGISTRY, {"version": 1, "models": {"demo": registration}})
        write_text(self.root, registration["entry"], self.entry.read_text())
        positive = {"id": "base/check", "specification": "Spec", "invariants": ["Inv"], "expected": None}
        negative = {**positive, "id": "break/check", "control": "base/check", "expected": "Inv",
                    "variants": ["Guard"], "constants": {"Guard": "FALSE"}}
        write_json(self.root, registration["cases"], {
            "version": 1, "constants": {"Guard": "TRUE"}, "cases": [negative, positive],
        })
        launch_options = {key: "-Xmx256m" for key in ("JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS")}
        summary = "6 states generated, 3 distinct states found, 0 states left on queue."
        for label, positive_seed, negative_seed, negative_rule, statuses in (
            ("valid control and violation", 1, 1, "Inv", ("pass", "violation")),
            ("wrong control seed", 2, 1, "Inv", ("profile-mismatch", "blocked-control")),
            ("wrong violation seed", 1, 2, "Inv", ("pass", "profile-mismatch")),
            ("wrong violation rule", 1, 1, "Other", ("pass", "tlc-error")),
        ):
            with self.subTest(label=label):
                calls = []

                def launch(command, *, cwd, stdout, timeout, **kwargs):
                    calls.append((command, timeout, set(kwargs.get("env", os.environ))))
                    control = "Guard = TRUE" in (cwd / "case.cfg").read_text()
                    seed = positive_seed if control else negative_seed
                    verdict = tlc.COMPLETE if control else f"Error: Invariant {negative_rule} is violated."
                    output = (*self.startup(), verdict, summary)
                    stdout.write(("\n".join(output) + "\n").replace("seed 1 ", f"seed {seed} "))
                    return SimpleNamespace(returncode=0 if control else 12)

                with (patch.dict(os.environ, launch_options),
                      patch.object(tlc, "tools", return_value=("/fake/java", "/fake/tlc.jar")),
                      patch.object(tlc.subprocess, "run", side_effect=launch)):
                    result = legacy_models.run_models(self.root, self.root / label, case_ids=["break/check"])
                rows = result["demo"]
                self.assertEqual([row["case"] for row in rows], ["base/check", "break/check"])
                self.assertEqual(tuple(row["status"] for row in rows), statuses)
                self.assertEqual([row["ok"] for row in rows],
                                 [expected in {"pass", "violation"} for expected in statuses])
                self.assertEqual(len(calls), 1 if statuses[1] == "blocked-control" else 2)
                for command, timeout, env_keys in calls:
                    self.assertEqual(timeout, 10)
                    self.assertTrue({"-showversion", "-XX:+PrintCommandLineFlags", "-Xmx512m",
                                     "-XX:+UseParallelGC", "-XX:ActiveProcessorCount=2"} <= set(command))
                    for flag in ("-workers", "-seed", "-fp"):
                        self.assertEqual(command[command.index(flag) + 1], "1")
                    self.assertFalse(env_keys & launch_options.keys())

    def test_receipt_rejects_misplaced_or_conflicting_startup_evidence(self):
        flags, java_version, java, vm, banner, profile = self.startup()
        startup = "\n".join((flags, java_version, java, vm, banner, profile)) + "\n"
        final = "6 states generated, 3 distinct states found, 0 states left on queue.\n"
        other_java = java.replace("+2", "+3")
        other_banner = banner.replace("2.19", "2.18")
        other_profile = profile.replace("seed 1 ", "seed 2 ")
        for index, (label, header) in enumerate((
            ("late-java", startup + other_java + "\n"),
            ("indented-java", startup.replace(java, "\t" + other_java + "\n" + java)),
            ("indented-banner", startup.replace(banner, "\t" + other_banner + "\n" + banner)),
            ("early-profile", startup.replace(banner, other_profile + "\n" + banner)),
            ("indented-profile", startup + "\t" + other_profile + "\n"),
            ("late-heap-conflict", startup + "\t-XX:MaxHeapSize=268435456\n"),
            ("late-heap-repeat", startup + flags + "\n"),
            ("early-verdict", startup),
        )):
            for rc, expected, verdict_line in (
                (0, None, tlc.COMPLETE),
                (12, "Inv", "Error: Invariant Inv is violated."),
            ):
                with self.subTest(label=label, rc=rc):
                    case = model_inputs.Case("test/result", expected, False, (), None, {},
                                             {"specification": "Spec"}, ("Inv",), ())
                    verdict_line += "\n"
                    output = (verdict_line + header if label == "early-verdict" else header + verdict_line) + final

                    def launch(_command, *, stdout, **kwargs):
                        stdout.write(output)
                        return SimpleNamespace(returncode=rc)

                    with patch.object(tlc.subprocess, "run", side_effect=launch):
                        result = tlc.run("/fake/java", "/fake/tlc.jar", self.entry, self.model, case,
                                         self.root / f"misplaced_{index}_{rc}")
                    self.assertEqual((result.status, result.rule, result.states, result.ok),
                                     ("profile-mismatch", None, None, False))

    def test_zero_and_malformed_distinct_states_never_pass(self):
        case = model_inputs.Case("base/check", None, False, (), None, {}, {"specification": "Spec"}, ("Inv",), ())
        progress = "Progress(3) at 2026-12-27 06:00:00: 100 states generated (100 s/min), 50 distinct states found (50 ds/min), 10 states left on queue."
        for idx, (lines, expected_states, expected_ok) in enumerate((
            (["0 distinct states found", tlc.COMPLETE], None, False),
            (["0 states generated, 0 distinct states found, 0 states left on queue.", tlc.COMPLETE], 0, False),
            (["-5 distinct states found", tlc.COMPLETE], None, False),
            ([", distinct states found", tlc.COMPLETE], None, False),
            (["0.5 distinct states found", tlc.COMPLETE], None, False),
            (["1,23 distinct states found", tlc.COMPLETE], None, False),
            (["+5 distinct states found", tlc.COMPLETE], None, False),
            (["05 distinct states found", tlc.COMPLETE], None, False),
            (["0 states generated, 5 distinct states found, 0 states left on queue.", tlc.COMPLETE], None, False),
            (["10 states generated, 5 distinct states found, 3 states left on queue.", tlc.COMPLETE], 5, False),
            ([progress, tlc.COMPLETE], None, False),
            ([progress, tlc.COMPLETE, "100 states generated, -5 distinct states found, 0 states left on queue."], None, False),
            ([tlc.COMPLETE], None, False),
            (["Finished computing initial states: 1 distinct state generated at 2026-12-27 06:00:00.",
              tlc.COMPLETE, "1 states generated, 1 distinct state found, 0 states left on queue."], 1, True),
            ([progress, tlc.COMPLETE,
              "10,000,000 states generated, 9,864,491 distinct states found, 0 states left on queue."], 9864491, True),
        )):
            with self.subTest(idx=idx, lines=lines):
                stub = self.make_stub(f"stub_{idx}", lines, 0)
                res = tlc.run(stub, "/fake/tlc.jar", self.entry, self.model, case, self.root / f"run_{idx}")
                self.assertEqual(res.states, expected_states)
                self.assertEqual(res.ok, expected_ok)

    def test_violation_counts_and_initial_state_violation(self):
        case = model_inputs.Case("break/v", "InvSafe", False, ("G",), "base/check",
                                 {"G": "FALSE"}, {"specification": "Spec"}, ("InvSafe", "OtherInv"), ("PropLive",))
        # 0 distinct states on violation -> ok=False
        s_zero = self.make_stub(
            "viol_zero",
            ["Error: Invariant InvSafe is violated.", "0 states generated, 0 distinct states found, 0 states left on queue."],
            12,
        )
        res_zero = tlc.run(s_zero, "/fake/tlc.jar", self.entry, self.model, case, self.root / "viol_zero")
        self.assertEqual((res_zero.status, res_zero.rule, res_zero.states, res_zero.ok), ("violation", "InvSafe", 0, False))

        # Initial-state violation without count line -> count=1, ok=True
        s_init = self.make_stub(
            "viol_init",
            ["Finished computing initial states: 1 distinct state generated at 2026-12-27 06:00:00.",
             "Error: Invariant InvSafe is violated by the initial state:"],
            12,
        )
        res_init = tlc.run(s_init, "/fake/tlc.jar", self.entry, self.model, case, self.root / "viol_init")
        self.assertEqual((res_init.status, res_init.rule, res_init.states, res_init.ok), ("violation", "InvSafe", 1, True))

        # Initial-state violation with malformed stats line -> ok=False
        s_init_bad = self.make_stub(
            "viol_init_bad",
            ["Error: Invariant InvSafe is violated by the initial state:", "-5 distinct states found"],
            12,
        )
        res_init_bad = tlc.run(s_init_bad, "/fake/tlc.jar", self.entry, self.model, case, self.root / "viol_init_bad")
        self.assertEqual((res_init_bad.states, res_init_bad.ok), (None, False))

        # Unexpected registered invariant violated -> ok=False
        s_wrong = self.make_stub(
            "viol_wrong",
            ["Error: Invariant OtherInv is violated.",
             "Error: The behavior up to this point is:",
             "10 states generated, 4 distinct states found, 2 states left on queue."],
            12,
        )
        res_wrong = tlc.run(s_wrong, "/fake/tlc.jar", self.entry, self.model, case, self.root / "viol_wrong")
        self.assertEqual((res_wrong.status, res_wrong.rule, res_wrong.states, res_wrong.ok), ("violation", "OtherInv", 4, False))

        # Realistic temporal property violation with plural message and lasso trace -> ok=True
        prop_case = model_inputs.Case("break/live", "PropLive", False, ("G",), "base/check",
                                      {"G": "FALSE"}, {"specification": "Spec"}, ("InvSafe",), ("PropLive",))
        s_prop = self.make_stub(
            "viol_prop",
            ["Error: Temporal properties were violated.",
             "Error: The following behavior constitutes a counter-example:",
             "Error: Back to state 1: <Next line 10>",
             "Checking temporal properties for the complete state space with 12 total distinct states at (2026-12-27 06:00:00)",
             "25 states generated, 12 distinct states found, 0 states left on queue."],
            13,
        )
        res_prop = tlc.run(s_prop, "/fake/tlc.jar", self.entry, self.model, prop_case, self.root / "viol_prop")
        self.assertEqual((res_prop.status, res_prop.rule, res_prop.states, res_prop.ok), ("violation", "PropLive", 12, True))

    def test_contradictory_verdicts_cannot_satisfy_a_case(self):
        invariant = "Error: Invariant InvSafe is violated."
        initial = "Error: Invariant InvSafe is violated by the initial state:"
        temporal = "Error: Temporal properties were violated."
        summary = "6 states generated, 3 distinct states found, 0 states left on queue."
        for idx, (expected, rc, lines) in enumerate((
            (None, 0, [tlc.COMPLETE, invariant, summary]),
            (None, 0, [tlc.COMPLETE, "  Error: Deadlock reached.", summary]),
            (None, 0, [tlc.COMPLETE, tlc.COMPLETE, summary]),
            (None, 0, [tlc.COMPLETE, "  " + tlc.COMPLETE, summary]),
            (None, 0, ["  " + tlc.COMPLETE, summary]),
            (None, 0, [tlc.COMPLETE, "  Temporal property PropLive was violated.", summary]),
            ("InvSafe", 12, [invariant, tlc.COMPLETE, summary]),
            ("InvSafe", 12, [invariant, "  " + tlc.COMPLETE, summary]),
            ("InvSafe", 12, [invariant, "  " + invariant, summary]),
            ("InvSafe", 12, [invariant, "Error: Invariant OtherInv is violated.", summary]),
            ("InvSafe", 12, [initial, invariant]),
            ("InvSafe", 12, [initial, "  " + initial]),
            ("InvSafe", 12, [initial, "Error: The behavior up to this point is:"]),
            ("InvSafe", 12, [invariant, "Error: Deadlock reached.", summary]),
            ("InvSafe", 12, [invariant, temporal, summary]),
            ("InvSafe", 13, ["Error: Temporal property InvSafe was violated.", summary]),
            ("PropLive", 12, ["Error: Invariant PropLive is violated.", summary]),
            ("PropLive", 13, [temporal, invariant, summary]),
            ("PropLive", 13, [temporal, temporal, summary]),
            ("PropLive", 13, [temporal, "  " + temporal, summary]),
            ("PropLive", 13, ["Temporal property PropLive was violated.",
                             "  Temporal property PropLive was violated.", summary]),
            ("PropLive", 13, [temporal, "Error: Temporal property OtherProp was violated.", summary]),
            ("PropLive", 13, [temporal, "Error: Deadlock reached.", summary]),
            (None, -9, [tlc.COMPLETE, summary]),
        )):
            with self.subTest(rc=rc, lines=lines):
                case = model_inputs.Case("test/check", expected, False, (), None, {},
                                         {"specification": "Spec"}, ("InvSafe",), ("PropLive",))
                stub = self.make_stub(f"bad_verdict_{idx}", lines, rc)
                result = tlc.run(stub, "/fake/tlc.jar", self.entry, self.model, case, self.root / f"verdict_{idx}")
                self.assertEqual((result.status, result.rule, result.ok), ("tlc-error", None, False))

    def test_unnamed_temporal_violation_needs_exactly_one_property(self):
        lines = ["Error: Temporal properties were violated.",
                 "6 states generated, 3 distinct states found, 0 states left on queue."]
        case = model_inputs.Case("test/live", "PropLive", False, (), None, {},
                                 {"specification": "Spec"}, (), ("PropLive", "OtherProp"))
        stub = self.make_stub("ambiguous_temporal", lines, 13)
        result = tlc.run(stub, "/fake/tlc.jar", self.entry, self.model, case, self.root / "ambiguous")
        self.assertEqual((result.status, result.rule, result.ok), ("tlc-error", None, False))

    def test_final_totals_must_follow_the_verdict(self):
        summary = "6 states generated, 3 distinct states found, 0 states left on queue."
        for index, (rc, expected, verdict_line) in enumerate((
            (0, None, tlc.COMPLETE),
            (12, "InvSafe", "Error: Invariant InvSafe is violated."),
            (12, "InvSafe", "Error: Invariant InvSafe is violated by the initial state:"),
            (13, "PropLive", "Error: Temporal properties were violated."),
        )):
            with self.subTest(rc=rc, verdict=verdict_line):
                case = model_inputs.Case("test/check", expected, False, (), None, {},
                                         {"specification": "Spec"}, ("InvSafe",), ("PropLive",))
                stub = self.make_stub(f"reordered_{index}", [summary, verdict_line], rc)
                result = tlc.run(stub, "/fake/tlc.jar", self.entry, self.model, case, self.root / f"reordered_{index}")
                self.assertFalse(result.ok)

    def test_named_temporal_violation_identifies_one_of_multiple_properties(self):
        case = model_inputs.Case("test/live", "PropLive", False, (), None, {},
                                 {"specification": "Spec"}, (), ("OtherProp", "PropLive"))
        lines = ["Temporal property PropLive was violated.",
                 "6 states generated, 3 distinct states found, 0 states left on queue."]
        stub = self.make_stub("named_temporal", lines, 13)
        result = tlc.run(stub, "/fake/tlc.jar", self.entry, self.model, case, self.root / "named")
        self.assertEqual((result.status, result.rule, result.states, result.ok),
                         ("violation", "PropLive", 3, True))

    def test_consistent_final_totals_and_first_state_exception(self):
        invariant = "Error: Invariant InvSafe is violated."
        initial = "Error: Invariant InvSafe is violated by the initial state:"
        summary = "8 states generated, 4 distinct states found, 0 states left on queue."
        later = "9 states generated, 5 distinct states found, 0 states left on queue."
        progress = "Progress(3) at 2026-12-27 06:00:00: 9 states generated, 5 distinct states found, 2 states left on queue."
        for idx, (lines, expected_count, ok) in enumerate((
            ([invariant, summary], 4, True),
            ([invariant, '/\\ note = "Contains -XX:MaxHeapSize=268435456 as data."', summary], 4, True),
            ([invariant], None, False),
            ([invariant, progress], None, False),
            ([invariant, summary, later], None, False),
            ([invariant, progress, summary], None, False),
            ([invariant, summary, progress, later], None, False),
            ([invariant, "8 states generated, 4 distinct states found, 5 states left on queue."], None, False),
            ([initial], 1, True),
            ([initial, summary], 4, True),
            ([initial, progress], None, False),
            ([initial, "0 states generated, 0 distinct states found, 0 states left on queue."], 0, False),
            ([initial, "Finished computing initial states: 0 distinct states generated at 2026-12-27 06:00:00."],
             None, False),
        )):
            with self.subTest(lines=lines):
                case = model_inputs.Case("test/initial", "InvSafe", False, (), None, {},
                                         {"specification": "Spec"}, ("InvSafe",), ())
                stub = self.make_stub(f"final_totals_{idx}", lines, 12)
                result = tlc.run(stub, "/fake/tlc.jar", self.entry, self.model, case, self.root / f"totals_{idx}")
                self.assertEqual((result.states, result.ok), (expected_count, ok))

    def test_timeout_is_never_ok(self):
        case = model_inputs.Case("base/slow", None, False, (), None, {}, {"specification": "Spec"}, ("Inv",), ())
        with patch.object(tlc.subprocess, "run", side_effect=subprocess.TimeoutExpired("java", 10)):
            res = tlc.run("/fake/java", "/fake/tlc.jar", self.entry, self.model, case, self.root / "timeout")
        self.assertEqual((res.status, res.states, res.returncode, res.ok), ("timeout", None, None, False))
