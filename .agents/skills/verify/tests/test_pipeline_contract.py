"""Regression controls for marker, scope and required-suite qualification."""

from contextlib import nullcontext
import csv
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from audit import result_names
import boundary_pipeline
from cli import parser
from context import Checkout
from contributor import scaffold_function
from generate import OBLIGATIONS, generate, source_marker
from inventory import Function, Inventory
from nextest_evidence import executed
from ratchet import MarkedItem, compare
import registered_checks
import pipeline
from proof_pipeline import Session
from refusals import Refusal
from scope import Selection, select, snapshot


class ContractTests(unittest.TestCase):
    def test_single_crate_comparison_uses_tree_without_workspace_phases(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "api").mkdir()
            source = root / "api/source.rs"
            source.write_text("fn before() {}\n")
            git = ["git", "-C", str(root)]
            subprocess.run([*git, "init", "-q"], check=True, timeout=30)
            subprocess.run([*git, "add", "--", "api/source.rs"], check=True, timeout=30)
            tree = subprocess.check_output([*git, "write-tree"], text=True, timeout=30).strip()
            source.write_text("fn after() {}\n")
            checkout = Checkout(root / ".agents/skills/verify")

            with self.assertRaisesRegex(Refusal, "Cannot resolve"):
                checkout.revision(tree)
            with snapshot(checkout, checkout.tree(tree), exact=True) as base:
                self.assertEqual((base / "api/source.rs").read_text(), "fn before() {}\n")

            args = parser().parse_args(["check", "--only-crate", "sample", "--phase", "inventory", "--base", tree])
            packages = {"sample": {}, "consumer": {}}
            with (patch.object(Checkout, "metadata", return_value=packages),
                  patch.object(Checkout, "revision", return_value="head"),
                  patch.object(pipeline.models, "selection") as models):
                result, _, selection = pipeline.plan(checkout, args)
            models.assert_not_called()
            self.assertEqual(selection.base, tree)
            self.assertEqual(selection.paths, ["api/source.rs"])
            self.assertEqual(selection.crates, ["sample"])
            self.assertEqual(selection.affected, ["sample"])

            session = SimpleNamespace(run=lambda *_args, **_kw: {"review": []}, close=lambda: None)
            with patch.object(pipeline, "module", return_value=SimpleNamespace(Session=lambda *_: session)) as module:
                self.assertEqual(pipeline.run(checkout, args, result, packages, selection), 0)
            module.assert_called_once_with("proof_pipeline", "inventory")
            self.assertEqual(result["qualification"], "crate-phase")
            self.assertEqual([row["id"] for row in result["phases"] if row["status"] == "passed"], ["inventory"])
            self.assertEqual({row["status"] for row in result["phases"]}, {"passed", "outside-request"})

            (root / ".gitattributes").write_text("api/source.rs export-ignore\n")
            subprocess.run([*git, "add", "--", ".gitattributes"], check=True, timeout=30)
            excluded = subprocess.check_output([*git, "write-tree"], text=True, timeout=30).strip()
            with self.assertRaisesRegex(Refusal, "Cannot export the complete base tree"):
                with snapshot(checkout, excluded, exact=True):
                    self.fail("An incomplete archive was reported as the base")

    def test_single_crate_comparison_requires_a_read_only_phase(self):
        for options in ([], ["--phase", "product"], ["--phase", "proofs", "--write"],
                        ["--phase", "inventory", "--crate", "sample"], ["--push"], ["--accept"]):
            with self.subTest(options=options):
                args = parser().parse_args(["check", "--only-crate", "sample", "--base", "HEAD", *options])
                with self.assertRaises(Refusal) as error:
                    pipeline.plan(None, args)
                self.assertEqual(error.exception.code, "CLI-OPTIONS")

    def test_single_crate_plan_cannot_qualify_a_package(self):
        options = ["--only-crate", "sample", "--base", "HEAD"]
        checkout = SimpleNamespace(tree=lambda ref: "tree", metadata=lambda: {"sample": {}},
                                   revision=lambda ref: "head")
        with patch.object(pipeline, "changed_against_tree", return_value=set()):
            result, _, _ = pipeline.plan(checkout, parser().parse_args(["plan", *options]))
        self.assertEqual(result["mode"], "crate-comparison")
        self.assertEqual(result["qualification"], "crate-plan")
        self.assertEqual(result["selection"]["base"], "tree")
        for command in ("plan", "check"):
            for extra in (["--push"], ["--accept", "--crate", "sample"], ["--crate", "sample"]):
                with self.subTest(command=command, extra=extra):
                    args = parser().parse_args([command, *options, *extra])
                    with self.assertRaises(Refusal) as error:
                        pipeline.plan(None, args)
                    self.assertEqual(error.exception.code, "CLI-OPTIONS")

    def test_tree_plan_does_not_report_unchanged_untracked_base_paths(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            checkout = Checkout(root / ".agents/skills/verify")
            checkout.git("init", "-q")
            (root / ".gitignore").write_text("*.ignored\n")
            source = root / "source.rs"
            source.write_text("fn retained() {}\n")
            checkout.git("add", "--", ".gitignore", source.name)
            base = checkout.git("write-tree").stdout.strip()
            checkout.git("rm", "--cached", "--", source.name)
            args = parser().parse_args(["plan", "--base", base, "--only-crate", "sample"])
            with (patch.object(Checkout, "metadata", return_value={"sample": {}}),
                  patch.object(Checkout, "revision", return_value="head")):
                result, _, _ = pipeline.plan(checkout, args)
                self.assertEqual(result["selection"]["paths"], [])
                source.write_text("fn changed() {}\n")
                (root / "staged.ignored").write_text("tracked\n")
                (root / "untracked.rs").write_text("fn added() {}\n")
                checkout.git("add", "-f", "--", "staged.ignored")
                index_before = checkout.git("write-tree").stdout
                result, _, _ = pipeline.plan(checkout, args)
                self.assertEqual(result["selection"]["paths"], ["source.rs", "staged.ignored", "untracked.rs"])
                self.assertEqual(checkout.git("write-tree").stdout, index_before)

    def test_single_crate_inventory_ignores_a_table_in_another_crate(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            checkout = Checkout(root / ".agents/skills/verify")
            checkout.git("init", "-q")
            registry = checkout.api / "formal/accepted.tsv"
            registry.parent.mkdir(parents=True)
            registry.write_text("crate\tboundary-test\tproved\tmodels\n")
            packages = {name: {"manifest_path": str(root / "api/crates" / name / "Cargo.toml")}
                        for name in ("sample", "other")}
            selected = SimpleNamespace(base=None, crates=["sample"])
            misplaced = root / "api/crates/other/tests/coverage.tsv"
            misplaced.parent.mkdir(parents=True)
            misplaced.write_text("control\n")

            Session(checkout, packages, selected, "crate-comparison").configure()
            with self.assertRaisesRegex(Refusal, "Misplaced table api/crates/other/") as error:
                Session(checkout, packages, selected, "comparison").configure()
            self.assertEqual(error.exception.code, "TABLE-LOCATION")
            selected_table = root / "api/crates/sample/tests/coverage.tsv"
            selected_table.parent.mkdir(parents=True)
            selected_table.write_text("control\n")
            with self.assertRaisesRegex(Refusal, "Misplaced table api/crates/sample/"):
                Session(checkout, packages, selected, "crate-comparison").configure()

    def test_single_crate_inventory_respects_nested_package_ownership(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            checkout = Checkout(root / ".agents/skills/verify")
            checkout.git("init", "-q")
            registry = checkout.api / "formal/accepted.tsv"
            registry.parent.mkdir(parents=True)
            registry.write_text("crate\tboundary-test\tproved\tmodels\n")
            parent = root / "api/crates/sample"
            child = parent / "child"
            packages = {name: {"manifest_path": str(path / "Cargo.toml")}
                        for name, path in (("sample", parent), ("child", child))}
            misplaced = child / "tests/coverage.tsv"
            misplaced.parent.mkdir(parents=True)
            misplaced.write_text("control\n")
            selected = SimpleNamespace(base=None, crates=["sample"])
            for tracked in (False, True):
                if tracked:
                    checkout.git("add", "--", misplaced.relative_to(root).as_posix())
                Session(checkout, packages, selected, "crate-comparison").configure()
                for mode in ("comparison", "push", "acceptance"):
                    with self.assertRaisesRegex(Refusal, "Misplaced table api/crates/sample/child/"):
                        Session(checkout, packages, selected, mode).configure()
                with self.assertRaisesRegex(Refusal, "Misplaced table api/crates/sample/child/"):
                    Session(checkout, packages, SimpleNamespace(base=None, crates=["child"]),
                            "crate-comparison").configure()
            sibling = parent / "child-extra/tests/coverage.tsv"
            sibling.parent.mkdir(parents=True)
            sibling.write_text("control\n")
            with self.assertRaisesRegex(Refusal, "Misplaced table api/crates/sample/child-extra/"):
                Session(checkout, packages, selected, "crate-comparison").configure()

    def test_single_crate_inventory_checks_only_its_own_acceptance_entries(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            location = Path(".agents/skills/verify")
            checkout = Checkout(root / location)
            checkout.git("init", "-q")
            previous = root / "base"
            registry = Path("api/formal/accepted.tsv")
            header = "crate\tboundary-test\tproved\tmodels\n"
            (root / registry).parent.mkdir(parents=True)
            (root / registry).write_text(header)
            selected = SimpleNamespace(base="tree", crates=["sample"])
            packages = {name: {"manifest_path": str(root / "api/crates" / name / "Cargo.toml")}
                        for name in ("sample", "other")}
            for old in (previous / location / "data/accepted.tsv", previous / registry):
                old.parent.mkdir(parents=True)
                old.write_text(header + "".join(
                    f"{name}\tcargo nextest run -p {name} --test boundary --locked\t1\t-\n"
                    for name in ("sample", "other")))
                for mode, expected in (("crate-comparison", {"sample"}), ("comparison", {"sample", "other"})):
                    with (self.subTest(layout=old, mode=mode),
                          patch("proof_pipeline.snapshot", return_value=nullcontext(previous)),
                          patch("proof_pipeline.previous_packages", return_value=packages)):
                        session = Session(checkout, packages, selected, mode)
                        try:
                            session.configure()
                            self.assertEqual({row["crate"] for row in session.reviews}, expected)
                            self.assertEqual({row["file"] for row in session.reviews}, {registry.as_posix()})
                            self.assertEqual({str(error).split()[-1] for error in session.errors}, expected)
                            self.assertTrue(all(error.code == "ACCEPT-ENTRY" for error in session.errors))
                        finally:
                            session.close()
                old.unlink()

    def test_scaffold_uses_the_workspace_acceptance_target(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            checkout = Checkout(root / ".agents/skills/verify")
            registry = checkout.api / "formal/accepted.tsv"
            registry.parent.mkdir(parents=True)
            registry.write_text("crate\tboundary-test\tproved\tmodels\n"
                                "sample\tcargo nextest run -p sample --test contract --locked\t1\t-\n")
            crate = checkout.api / "crates/sample"
            target = crate / "tests/contract.rs"
            package = {"manifest_path": str(crate / "Cargo.toml"),
                       "targets": [{"kind": ["test"], "name": "contract", "src_path": str(target)}]}
            with patch.object(Checkout, "metadata", return_value={"sample": package}):
                scaffold_function(checkout, "sample", "value", "value")
            self.assertIn("value_contract", target.read_text())
            self.assertFalse((crate / "tests/boundary.rs").exists())

    def test_single_crate_boundary_phase_refuses_a_missing_target(self):
        session = Session.__new__(Session)
        session.mode = "crate-comparison"
        session.current_registry = {}
        session.old_registry = {}
        session.prepared = {"sample": SimpleNamespace(rows=[], claims={})}
        session.packages = {"sample": {"targets": []}}
        with self.assertRaisesRegex(Refusal, "missing boundary test target") as error:
            session.boundary_tests()
        self.assertEqual(error.exception.code, "BOUNDARY-MISSING")

    def test_failed_base_compilation_remains_a_refusal(self):
        session = Session.__new__(Session)
        session.checkout = SimpleNamespace(api=Path("/current/api"))
        session.previous_tree = Path("/base")
        session.old_members = {"sample": {"manifest_path": "/base/sample/Cargo.toml"}}
        session.selection = SimpleNamespace(base="tree")
        failure = Refusal("INV-COMPILER", "missing expanded item")
        with patch("proof_pipeline.inspect", side_effect=failure):
            with self.assertRaises(Refusal) as error:
                session.previous("sample")
        self.assertIs(error.exception, failure)

    def test_diagnostic_write_requires_the_proofs_phase(self):
        args = parser().parse_args(["check", "--base", "HEAD", "--phase", "inventory", "--write"])
        with self.assertRaisesRegex(Refusal, "--write requires the proofs phase") as raised:
            pipeline.plan(None, args)
        self.assertEqual(raised.exception.code, "CLI-OPTIONS")

    def test_direction_failure_keeps_shared_name_findings(self):
        sample = {"metadata": {"cma": {"draft": False}}}
        direction = Refusal("BOUNDARY-DIRECTION", "Invalid layer edge")
        vocabulary = Refusal("BOUNDARY-NAMES", "Forbidden name")
        with (patch.object(boundary_pipeline, "architecture", side_effect=direction),
              patch.object(boundary_pipeline, "names", side_effect=vocabulary),
              patch.object(boundary_pipeline, "lint_names") as lint):
            with self.assertRaises(Refusal) as raised:
                boundary_pipeline.check(None, {"sample": sample}, None)
        lint.assert_not_called()
        self.assertEqual(raised.exception.code, "BOUNDARY-DIRECTION")
        extra, = raised.exception.fields["additional_refusals"]
        self.assertEqual((extra["code"], extra["detail"]), ("BOUNDARY-NAMES", "Forbidden name"))

    def run_comparison(self, *options, mode="comparison", failure=None, missing=()):
        args = parser().parse_args(["check", "--base", "HEAD", *options])
        selection = Selection("base", "head", [], ["sample"], ["sample"], [], False, "fixture")
        suites = {name: ([{"id": name}], []) for name in ("agreement", "exploration", "locks")}
        result = {"mode": mode, "phases": pipeline.phase_list(mode, selection, [1], suites),
                  "selection": {}, "suites": suites, "models": [], "model_refusals": [],
                  "refusals": [], "review": []}
        calls = []

        def execute(name):
            calls.append(name)
            if name in missing:
                raise Refusal(missing[name], name)
            return {}

        def boundary(*_):
            calls.append("boundaries")
            raise failure or Refusal("BOUNDARY-DIRECTION", "same layer", findings=True,
                                     additional_refusals=[{"code": "BOUNDARY-NAMES", "detail": "name"}])

        def registered(_checkout, _packages, _selection, name, *_, **kwargs):
            return execute(name)

        with (patch.object(boundary_pipeline, "plan", return_value=[{"kind": "charter"}]),
              patch.object(pipeline, "boundaries", side_effect=boundary),
              patch.object(Session, "run", side_effect=lambda name, **kw: execute(name)),
              patch.object(Session, "write") as write,
              patch.object(pipeline.registered_checks, "run", side_effect=registered),
              patch.object(pipeline.models, "run", side_effect=lambda *_: execute("models")),
              patch.object(pipeline.product, "run", side_effect=lambda *a, **kw: execute("product"))):
            self.assertEqual(pipeline.run(None, args, result, {}, selection), 1)
        write.assert_not_called()
        self.assertEqual(result["review"], [{"kind": "charter"}])
        phases = {row["id"]: row for row in result["phases"]}
        self.assertEqual(phases["boundaries"]["status"], "failed")
        return calls, phases, [row["code"] for row in result["refusals"]]

    def test_boundary_findings_keep_all_independent_comparison_results(self):
        for options in ([], ["--write"]):
            calls, phases, codes = self.run_comparison(*options)
            self.assertEqual(calls, list(pipeline.PHASES))
            self.assertEqual(codes, ["BOUNDARY-DIRECTION", "BOUNDARY-NAMES"])
            self.assertTrue(all(phases[key]["status"] == "passed" for key in calls[1:]))
        calls, _, codes = self.run_comparison(failure=Refusal("BOUNDARY-NAMES", "vocabulary", findings=True))
        self.assertEqual(calls, list(pipeline.PHASES))
        self.assertEqual(codes, ["BOUNDARY-NAMES"])

    def test_comparison_keeps_prerequisites_and_other_failures(self):
        missing = {"inventory": "INV-CALL", "agreement": "SUITE-FAILED", "models": "MODEL-INPUT"}
        calls, phases, codes = self.run_comparison(missing=missing)
        self.assertEqual(calls, ["boundaries", "inventory", "agreement", "locks", "models", "product"])
        self.assertEqual(codes, ["BOUNDARY-DIRECTION", "BOUNDARY-NAMES", *missing.values()])
        for key in ("proofs", "boundary-tests", "mutation", "review", "exploration"):
            self.assertEqual(phases[key]["status"], "not-run")
            self.assertIn("agreement" if key == "exploration" else "inventory", phases[key]["reason"])
        for key in missing:
            self.assertEqual(phases[key]["status"], "failed")
        self.assertEqual(phases["product"]["status"], "passed")

    def test_comparison_does_not_mutate_after_failed_tests_or_continue_after_tool_failure(self):
        calls, phases, codes = self.run_comparison(missing={"boundary-tests": "BOUNDARY-FAILED"})
        self.assertEqual(calls, [name for name in pipeline.PHASES if name != "mutation"])
        self.assertEqual(phases["mutation"]["status"], "not-run")
        self.assertIn("boundary-tests", phases["mutation"]["reason"])
        self.assertEqual(codes[-1], "BOUNDARY-FAILED")
        calls, _, _ = self.run_comparison(missing={"inventory": "TOOL-TIMEOUT"})
        self.assertEqual(calls, ["boundaries", "inventory"])
        calls, _, _ = self.run_comparison(missing={"mutation": "MUT-WATCHDOG"})
        self.assertEqual(calls, list(pipeline.PHASES[:5]))

    def test_boundary_continuation_is_limited_to_comparison_findings(self):
        for mode in ("acceptance", "push"):
            calls, _, _ = self.run_comparison(mode=mode)
            self.assertEqual(calls, ["boundaries"])
        calls, phases, _ = self.run_comparison("--phase", "boundaries")
        self.assertEqual(calls, ["boundaries"])
        self.assertEqual(phases["product"]["status"], "outside-request")
        for failure in (Refusal("INPUT-MISSING", "policy"), OSError("input"),
                        Refusal("BOUNDARY-DIRECTION", "missing report"),
                        Refusal("BOUNDARY-NAMES", "failed Clippy build")):
            calls, _, _ = self.run_comparison(failure=failure)
            self.assertEqual(calls, ["boundaries"])

    def test_direction_and_unavailable_naming_tool_are_both_reported(self):
        sample = {"metadata": {"cma": {"draft": False}}}
        direction = Refusal("BOUNDARY-DIRECTION", "same layer", findings=True)
        with (patch.object(boundary_pipeline, "architecture", side_effect=direction),
              patch.object(boundary_pipeline, "names", side_effect=subprocess.TimeoutExpired("names", 2)),
              self.assertRaises(Refusal) as error):
            boundary_pipeline.check(None, {"sample": sample}, None)
        self.assertEqual(error.exception.code, "BOUNDARY-DIRECTION")
        self.assertFalse(error.exception.fields["findings"])
        other, = error.exception.fields["additional_refusals"]
        self.assertEqual(other["code"], "TOOL-TIMEOUT")

    def test_tool_failure_in_a_group_stops_checks_and_preserves_prior_errors(self):
        for field in ({"causes": ["INV-MARKER", "TOOL-TIMEOUT"]},
                      {"additional_refusals": [{"code": "TOOL-TIMEOUT"}]}):
            with (patch.object(Session, "run", side_effect=Refusal("INV-MARKER", "item", **field)),
                  patch.object(Session, "close", side_effect=OSError("cleanup")),
                  patch.object(pipeline.product, "run") as product,
                  patch.object(boundary_pipeline, "plan", return_value=[]),
                  patch.object(pipeline, "boundaries", side_effect=Refusal("BOUNDARY-NAMES", "name", findings=True))):
                args = parser().parse_args(["check", "--base", "HEAD"])
                phases = [{"id": key, "required": True} for key in ("boundaries", "inventory", "product")]
                result = {"mode": "comparison", "phases": phases, "refusals": [], "review": []}
                self.assertEqual(pipeline.run(None, args, result, {}, None), 1)
                product.assert_not_called()
                self.assertEqual([row["code"] for row in result["refusals"]],
                                 ["BOUNDARY-NAMES", "INV-MARKER",
                                  *(item["code"] for item in field.get("additional_refusals", [])), "INPUT-MISSING"])
        calls, _, codes = self.run_comparison(missing={"proofs": "TOOL-PIN"})
        self.assertEqual(calls, ["boundaries", "inventory", "proofs"])
        self.assertEqual(codes[-1], "TOOL-PIN")

    def test_architecture_report_must_agree_with_rows_and_exit(self):
        data = {"summary": {"conforms": False, "passes_transition": True, "known": 1, "new": 0},
                "violations": [{"known": True, "path": [{"from": "left", "to": "right"}]}],
                "missing_policy": []}
        self.assertTrue(boundary_pipeline.consistent_report(data, 0))
        self.assertFalse(boundary_pipeline.consistent_report(data, 1))
        self.assertFalse(boundary_pipeline.consistent_report(dict(data, violations=[]), 0))
        self.assertFalse(boundary_pipeline.consistent_report(dict(data, missing_policy=["right"]), 2))
        data["summary"].update(known=0, new=1, passes_transition=False)
        self.assertFalse(boundary_pipeline.consistent_report(data, 1))
        data["violations"][0]["known"] = False
        self.assertTrue(boundary_pipeline.consistent_report(data, 1))

    def test_tool_errors_keep_their_original_diagnostic_in_wrapped_checks(self):
        suite = Refusal("SUITE-FAILED", "test execution")
        suite.__cause__ = Refusal("BOUNDARY-FAILED", "runner unavailable", tool_failure=True)
        self.assertTrue(pipeline.equipment_failed(suite))
        self.assertTrue(pipeline.equipment_failed(Refusal("PROOF-FAILED", "interrupted", tool_failure=True)))
        for state in ("timeout", "tlc-error", "violation"):
            failure = Refusal("MODEL-CASE", "model check", model_cases={"queue": [{"status": state}]})
            self.assertEqual(pipeline.equipment_failed(failure), state != "violation")
        self.assertFalse(pipeline.equipment_failed(Refusal("PROOF-FAILED", "postcondition")))

    def test_inventory_preserves_verifier_interruptions_in_any_position(self):
        issue = Refusal("INV-CALL", "call")
        stopped = Refusal("PROOF-FAILED", "verifier interrupted", tool_failure=True)
        denied = Refusal("PROOF-FAILED", "postcondition", tool_failure=False)
        for names in (["left"], ["left", "right"]):
            selection = Selection("base", "head", [], names, names, [], False, "fixture")
            for errors in ([stopped], [issue, stopped], [stopped, issue], [issue, denied]):
                session = Session(None, {}, selection, "comparison")
                self.addCleanup(session.close)
                session.errors = errors
                with patch.object(session, "prepare"), self.assertRaises(Refusal) as raised:
                    session.run("inventory")
                self.assertEqual(raised.exception.code, errors[0].code)
                self.assertEqual(pipeline.equipment_failed(raised.exception), stopped in errors)
                self.assertEqual(len(raised.exception.fields.get("additional_refusals", [])),
                                 len(errors) - 1 if len(names) > 1 else 0)

    def test_comparison_retains_prior_package_findings_on_inventory_abort(self):
        errors = [(subprocess.TimeoutExpired(["compiler"], 10), "TOOL-TIMEOUT"),
                  (subprocess.CalledProcessError(2, ["compiler"]), "TOOL-FAILED"),
                  (KeyError("missing"), "INPUT-FORMAT"), (TypeError("data"), "INPUT-FORMAT")]
        names = ["left", "right", "last"]
        selection = Selection("base", "head", [], names, names, [], False, "fixture")
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        checkout = SimpleNamespace(root=Path(directory.name))
        packages = {name: {"name": name, "manifest_path": str(checkout.root / name / "Cargo.toml")}
                    for name in names}
        for error, code in errors:
            with self.subTest(code=code):
                session = Session(checkout, packages, selection, "comparison")
                self.addCleanup(session.close)
                with (patch.object(session, "configure"),
                      patch.object(session, "previous", side_effect=[Refusal("INV-CALL", "left"), error]) as previous,
                      self.assertRaises(Refusal) as raised):
                    session.run("inventory")
                self.assertEqual(previous.call_count, 2)
                self.assertEqual(session.attempted, {"left", "right"})
                self.assertEqual(raised.exception.code, "INV-CALL")
                self.assertEqual(str(raised.exception), "left")
                self.assertEqual([item["code"] for item in raised.exception.fields["additional_refusals"]], [code])
                self.assertTrue(pipeline.equipment_failed(raised.exception))

    def test_verus_results_distinguish_same_named_trait_methods(self):
        narrow = "<Sample as From<u32>>::from"
        wide = "<Sample as From<u64>>::from"
        inventory = Inventory({name: Function("lib.rs", 2, 4, 2, "") for name in (narrow, wide)})
        methods = [{"def-path": name.replace("From", "std::convert::From"), "mode:": "exec", "success": passed}
                   for name, passed in ((narrow, True), (wide, False))]
        result = {"times-ms": {"smt": {"smt-run-module-times": [{"function-breakdown": methods}]}}}
        self.assertEqual(result_names(result, inventory), {narrow})
        self.assertEqual(result_names(result, inventory, success=False), {wide})

    def test_diagnostic_review_does_not_count_unexecuted_proofs(self):
        session = Session(None, {}, None, "comparison")
        self.addCleanup(session.close)
        session.report.entries.append({"code": "RULE-CHANGED"})
        with patch.object(session, "prepare") as prepare, patch.object(session, "acceptance_counts") as count:
            receipt = session.run("review", diagnostic_only=True)
            prepare.assert_called_once_with(include_consumers=False)
            count.assert_not_called()
            self.assertEqual(receipt["review"], [{"code": "RULE-CHANGED", "label": "proof-rule-change"}])
            session.run("review")
            count.assert_called_once_with()

    def test_not_applicable_diagnostic_refuses_with_phase_status(self):
        selection = Selection("base", "head", [], [], [], [], False, "fixture")
        result = {"mode": "comparison", "phases": pipeline.phase_list("comparison", selection, [], {}),
                  "review": [], "refusals": []}
        args = SimpleNamespace(phase="product", write=False)
        with patch.object(pipeline.product, "run") as product:
            self.assertEqual(pipeline.run(None, args, result, {}, selection), 1)
            product.assert_not_called()
        self.assertEqual(result["qualification"], "phase")
        self.assertEqual([item["code"] for item in result["refusals"]], ["CLI-OPTIONS"])
        statuses = {phase["id"]: phase["status"] for phase in result["phases"]}
        self.assertEqual(statuses.pop("product"), "not-applicable")
        self.assertEqual(set(statuses.values()), {"outside-request"})

    def test_obligation_cannot_supply_a_removed_marker(self):
        with TemporaryDirectory() as folder:
            crate = Path(folder)
            (crate / "formal").mkdir()
            with (crate / "formal/obligations.tsv").open("w") as stream:
                writer = csv.writer(stream, delimiter="\t")
                writer.writerow(OBLIGATIONS)
                writer.writerow(["value", "no decision", "no decision", "Carry input.", "No branch.", "projection", ""])
            fn = Function("lib.rs", 2, 4, 2, "pub fn value(input: u8) -> u8 { input }")
            inv = Inventory({"value": fn})
            result, = generate(crate, inv, allow_unmarked=True, package_name="sample")
            self.assertEqual(result["status"], "unmarked")
            before = {"value": MarkedItem("no decision", "No branch.", "same", "src/lib.rs", 2)}
            after = {"value": MarkedItem(source_marker(fn), "", "same", "src/lib.rs", 2)}
            errors = compare(crate.name, before, after, accepted=False)["errors"]
            self.assertEqual({code for code, _ in errors}, {"INV-UNMARKED", "INV-COUNT"})
            self.assertEqual(compare(crate.name, after, after, accepted=True)["errors"][0][0], "ACCEPT-OPEN")
            fn.docs = "formal: blocked — Carry input. | boundary_case"
            (crate / "src").mkdir()
            (crate / "src/lib.rs").write_text(f"// {fn.docs}\n{fn.text}\n")
            with self.assertRaises(Refusal) as refused:
                generate(crate, inv, allow_unmarked=True, package_name="sample")
            self.assertEqual(refused.exception.code, "INV-MARKER")

    def test_requested_crate_adds_to_the_affected_set(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            data = root / "api/formal"
            data.mkdir(parents=True, exist_ok=True)
            (data / "product-inputs.json").write_text('{"shared_paths":[],"test_programs":[],"image_packages":{}}')
            checkout = SimpleNamespace(root=root, skill=root / ".agents/skills/verify", revision=lambda _: "head",
                                       git=lambda *a, **kw: SimpleNamespace(stdout=""))
            packages = {name: {"manifest_path": str(root / f"api/crates/{name}/Cargo.toml"),
                               "targets": [], "dependencies": []} for name in ("left", "right")}
            with patch("scope.changed", return_value=({"api/crates/left/src/lib.rs"}, False)), \
                 patch("scope.literal_reads", return_value=set()):
                details = select(checkout, packages, "base", ["right"], "comparison")
            self.assertEqual(details.crates, ["left", "right"])
            self.assertEqual(details.affected, ["left", "right"])

    def test_acceptance_images_follow_the_crate_and_keep_the_base_paths(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            data = root / "api/formal"
            data.mkdir(parents=True, exist_ok=True)
            (data / "product-inputs.json").write_text(json.dumps({
                "shared_paths": [], "test_programs": [],
                "image_packages": {"left-image": ["left"], "right-image": ["right"]},
            }), encoding="utf-8")
            deployment = root / ".github/scripts/deployables.json"
            deployment.parent.mkdir(parents=True)
            deployment.write_text("{}", encoding="utf-8")
            checkout = SimpleNamespace(root=root, skill=root / ".agents/skills/verify", revision=lambda _: "head",
                                       git=lambda *a, **kw: SimpleNamespace(stdout=""))
            packages = {name: {"manifest_path": str(root / f"api/crates/{name}/Cargo.toml"),
                               "targets": [], "dependencies": []} for name in ("left", "right")}
            paths = {"api/crates/right/src/lib.rs"}
            for wide in (False, True):
                with self.subTest(wide=wide), patch("scope.changed", return_value=(paths, wide)), \
                        patch("scope.literal_reads", return_value=set()):
                    details = select(checkout, packages, "base", ["left"], "acceptance")
                    self.assertEqual(details.crates, ["left"])
                    self.assertEqual(details.affected, ["left"])
                    self.assertEqual(details.images, ["left-image"])
                    self.assertEqual(details.paths, sorted(paths))
                    self.assertEqual(details.base, "base")

    def test_agreement_precedes_exploration_across_owners(self):
        agreement = {"id": "store-check", "package": "store", "phase": "agreement", "owners": ["store"]}
        exploration = {"id": "search", "package": "protocol", "phase": "exploration",
                       "owners": ["protocol"], "agreement": ["store-check"]}
        selected = Selection("base", "head", [], ["protocol"], ["protocol"], [], False, "fixture")
        registry = {row["id"]: row for row in (agreement, exploration)}
        calls = []
        with patch.object(registered_checks, "catalog", return_value=(registry, [])), \
             patch.object(registered_checks, "run_cases", side_effect=lambda _, row: calls.append(row["id"]) or row):
            ready, pending = registered_checks.selected(None, {}, selected, "agreement")
            self.assertEqual(ready, [agreement])
            self.assertEqual(pending, [])
            receipts = {}
            registered_checks.run(None, {}, selected, "exploration", receipts)
            registered_checks.run(None, {}, selected, "agreement", receipts)
        self.assertEqual(calls, ["store-check", "search"])

    def test_requirement_cannot_use_another_crates_suite(self):
        suite = {"id": "store-check", "phase": "agreement", "owners": ["store"]}
        required = {"owner": "protocol", "phase": "agreement", "rule": "Same committed output", "checks": ["store-check"]}
        selected = Selection("base", "head", [], ["protocol", "store"], [], [], True, "fixture")
        with patch.object(registered_checks, "catalog", return_value=({"store-check": suite}, [required])):
            suites, pending = registered_checks.selected(None, {}, selected, "agreement")
            self.assertEqual(suites, [suite])
            self.assertEqual(pending, ["protocol: Same committed output"])
            with self.assertRaisesRegex(Refusal, "Missing agreement cases"):
                registered_checks.run(None, {}, selected, "agreement", {})

    def test_diagnostic_exploration_reports_all_missing_inputs(self):
        required = [{"owner": "protocol", "phase": phase, "rule": rule, "checks": []}
                    for phase, rule in (("agreement", "Store write"), ("exploration", "Result order"))]
        selected = Selection("base", "head", [], ["protocol"], [], [], False, "fixture")
        with patch.object(registered_checks, "catalog", return_value=({}, required)):
            with self.assertRaisesRegex(Refusal, "Store write\nMissing exploration cases for protocol: Result order"):
                registered_checks.run(None, {}, selected, "exploration", {})

    def test_only_passing_named_target_counts(self):
        target = {"crate": "counter", "test_binary": "revisions", "kind": "test"}
        records = [
            {"type": "suite", "event": "started", "test_count": 2, "nextest": target},
            {"type": "test", "event": "started", "name": "counter::revisions$valid"},
            {"type": "test", "event": "ok", "name": "counter::revisions$valid", "exec_time": 0.01},
            {"type": "test", "event": "started", "name": "counter::revisions$ignored"},
            {"type": "suite", "event": "ok", "passed": 1, "failed": 0, "ignored": 1,
             "measured": 0, "filtered_out": 0, "exec_time": 0.01, "nextest": target},
        ]
        output = "\n".join(map(json.dumps, records))
        self.assertEqual(executed(output, "counter", "revisions"), {"valid"})
        with self.assertRaises(Refusal):
            executed(output, "counter", "other")

    def test_adoption_looks_at_tree_shape_and_derives_owner(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            api = root / "api"
            candidates = api / "crates"
            for name in ("holder", "unrelated"):
                (candidates / name / "src").mkdir(parents=True)
                (candidates / name / "Cargo.toml").write_text("[package]\n")
            (candidates / "holder/src/input.rs").write_text("pub fn input() {}\n")
            (api / "formal").mkdir()
            (api / "formal/coverage.tsv").write_text(
                "function\tfile\tlines\tdecision\tstatus\treason\tpredicate\tclient\tcontrol\tcategory\n"
                "input\tinput.rs\t1-1\tCarry input.\tno decision\tReason.\t\t\t\tvalue\n"
            )
            git = ["git", "-C", root]
            subprocess.run([*git, "init", "-q"], check=True)
            author = ["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgSign=false"]
            paths = ["api/crates/holder/Cargo.toml", "api/crates/holder/src/input.rs",
                     "api/crates/unrelated/Cargo.toml", "api/formal/coverage.tsv"]
            subprocess.run([*git, "add", "--", *paths], check=True)
            subprocess.run([*git, *author, "commit", "-s", "-qm", "Set base without skill"], check=True)
            (root / "README.md").write_text("An unrelated change\n")
            subprocess.run([*git, "add", "--", "README.md"], check=True)
            subprocess.run([*git, *author, "commit", "-s", "-qm", "Update outside the proof package"], check=True)
            (api / "formal/coverage.tsv").unlink()
            skill = root / ".agents/skills/verify"
            data = api / "formal"
            data.mkdir(parents=True, exist_ok=True)
            registry = data / "accepted.tsv"
            registry.write_text("crate\tboundary-test\tproved\tmodels\n")
            checkout = Checkout(skill)
            packages = {name: {"manifest_path": str(candidates / name / "Cargo.toml")}
                        for name in ("holder", "unrelated")}
            selection = Selection(checkout.revision("HEAD"), checkout.revision("HEAD"), [], [], [], [], False, "fixture")

            def members(_, tree):
                return {name: {"manifest_path": str(tree / "api/crates" / name / "Cargo.toml")}
                        for name in packages}

            with patch("proof_pipeline.previous_packages", side_effect=members):
                session = Session(checkout, packages, selection, "comparison")
                try:
                    session.configure()
                    self.assertEqual(list(session.prior_tables), ["holder"])
                finally:
                    session.close()
                skill.mkdir(parents=True)
                (skill / "SKILL.md").write_text("# Existing entry\n")
                subprocess.run([*git, "add", "--", ".agents/skills/verify/SKILL.md"], check=True)
                subprocess.run([*git, *author, "commit", "-s", "-qm", "Create an incomplete existing skill"], check=True)
                selection.base = checkout.revision("HEAD")
                session = Session(checkout, packages, selection, "comparison")
                try:
                    with self.assertRaisesRegex(Refusal, "Missing acceptance registry"):
                        session.configure()
                finally:
                    session.close()
