"""Exercise legacy proof-table checks with synthetic compiler and verifier receipts."""

from contextlib import nullcontext, redirect_stderr, redirect_stdout
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from audit import CLAIM
import cargo_inputs
import cli
from context import Checkout
from generate import confirmed, render
from inventory import Function, Inventory
import proof_pipeline
from refusals import Refusal


class CompatibilityCoverage(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.checkout = Checkout(root / ".agents/skills/verify")
        self.registry = self.checkout.api / "formal"
        self.registry.mkdir(parents=True)
        self.accepted = self.registry / "accepted.tsv"
        self.accepted.write_text("crate\tboundary-test\tproved\tmodels\n")
        (self.registry / "product-inputs.json").write_text(
            '{"shared_paths":[],"test_programs":[],"image_packages":{}}\n')
        self.packages, self.inventories, self.tables = {}, {}, {}
        self.expected = {}
        self.add_package("reading", "station")
        self.enterContext(patch.object(Checkout, "metadata", return_value=self.packages))
        self.enterContext(patch.object(Checkout, "revision", return_value="fixture-head"))
        self.enterContext(patch.object(Checkout, "git", side_effect=self.git_files))
        self.enterContext(patch.object(proof_pipeline, "selection_index", return_value=nullcontext({})))
        self.enterContext(patch.object(cargo_inputs, "locked_workspace", side_effect=self.locked_workspace))
        self.enterContext(patch.object(proof_pipeline, "inspect", side_effect=self.inspect))
        self.proofs = self.enterContext(patch.object(proof_pipeline.engine, "verify", side_effect=self.confirm))
        self.controls = self.enterContext(patch.object(proof_pipeline.engine, "negative"))
        self.tests = self.enterContext(patch("nextest_evidence.ListOrRun.run", return_value={"reading_case"}))
        self.product = self.enterContext(patch("product.run", return_value={}))

    def add_package(self, name, directory, dependency=None, *, alias=None):
        crate = self.checkout.api / "crates" / directory
        (crate / "src").mkdir(parents=True)
        (crate / "formal/client").mkdir(parents=True)
        (crate / "formal/negative").mkdir()
        body = "pub fn reading() -> u8 { 7 }"
        definition = "pub open spec fn expected_reading() -> u8 { 7 }"
        (crate / "src/lib.rs").write_text(f"{body}\n{definition}\n")
        (crate / "formal/client/client.rs").write_text(
            "proof fn caller() {\n"
            "    assert(reading() == expected_reading()); // checks expected_reading with caller in reading_case\n"
            "}\n")
        for kind, line, original in (("body", 1, body), ("definition", 2, definition)):
            (crate / "formal/negative" / f"expected_reading-{kind}.patch").write_text(
                f"--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n"
                f"-{original}\n+{original.replace('7', '8')}\n")
        self.packages[name] = {
            "name": name, "id": f"fixture:{name}", "manifest_path": str(crate / "Cargo.toml"),
            "targets": [
                {"name": name, "kind": ["lib"], "crate_types": ["lib"], "src_path": str(crate / "src/lib.rs")},
                {"name": "boundary", "kind": ["test"], "crate_types": ["bin"],
                 "src_path": str(crate / "tests/boundary.rs")},
            ],
            "dependencies": [{"name": dependency, "rename": alias,
                              "path": str(Path(self.packages[dependency]["manifest_path"]).parent)}]
                            if dependency else [],
        }
        statement = "ensures expected_reading() == result"
        self.inventories[name] = Inventory(
            functions={"reading": Function("lib.rs", 1, 1, 1, body, statement=statement,
                                          predicate="expected_reading", line=1, choice=True)},
            specs={"expected_reading": Function("lib.rs", 2, 2, 2, definition)},
        )
        self.expected[name] = {
            "function": "reading", "file": "lib.rs", "decision": statement, "status": "proved",
            "reason": "Contract: expected_reading", "predicate": "expected_reading",
            "client": "caller", "control": "expected_reading", "category": "proof",
            "crates": name, "kind": "deciding", "boundary": "reading_case",
        }
        self.tables[name] = crate / "formal/coverage.tsv"
        self.tables[name].write_text(render([self.expected[name]]))

    def locked_workspace(self, workspace, api, name, *, base_revision=None):
        self.assertEqual((workspace, api, name, base_revision),
                         (self.checkout.api, self.checkout.api, "workspace", None))
        nodes = [{"id": package["id"], "deps": [
            {"name": dep["rename"] or dep["name"], "pkg": self.packages[dep["name"]]["id"],
             "dep_kinds": [{"kind": None}]} for dep in package["dependencies"]
        ]} for package in self.packages.values()]
        return ({"workspace_root": str(workspace), "workspace_members": [node["id"] for node in nodes],
                 "resolve": {"nodes": nodes}}, "fixture-host", "fixture-host")

    def register_import(self, caller, alias, producer):
        self.tables[caller].with_name("imports.json").write_text(json.dumps({"schema": 1, "imports": [{
            "caller": caller, "caller_kind": "lib", "alias": alias, "package": producer,
            "version": "0.1.0", "library": producer, "crate_types": ["lib"], "features": [],
        }]}))

    def add_proof_consumers(self):
        self.add_package("display", "console", "reading", alias="sensor")
        self.add_package("history", "archive", "display", alias="view")
        self.register_import("display", "sensor", "reading")
        self.register_import("history", "view", "display")

    def git_files(self, *args, **_kwargs):
        self.assertEqual(args, ("ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "api"))
        paths = [path.relative_to(self.checkout.root).as_posix() for path in self.tables.values()]
        return SimpleNamespace(stdout="\0".join([*paths, ""]))

    def inspect(self, package, *_args, refresh=None):
        return self.inventories[package["name"]], []

    def confirm(self, _crate, rows, _targets, inventory, _claims, *, refresh=None):
        self.assertEqual([row["status"] for row in rows if row["function"] == "reading"], [CLAIM])
        receipt = {"verification-results": {
            "is-verifying-entire-crate": True, "success": True, "errors": 0,
        }, "times-ms": {"smt": {"smt-run-module-times": [{"function-breakdown": [
            {"def-path": "reading", "success": True, "mode:": "exec"},
        ]}]}}}
        confirmed(rows, receipt, inventory)

    def invoke(self, *args):
        self.proofs.reset_mock()
        self.controls.reset_mock()
        self.tests.reset_mock()
        self.product.reset_mock()
        stdout, stderr = StringIO(), StringIO()
        with redirect_stdout(stdout), redirect_stderr(stderr):
            status = cli.main(self.checkout.skill, ["compat", "--json", *args])
        return status, json.loads(stdout.getvalue()), stderr.getvalue()

    def assert_refusal(self, code, *args):
        status, result, stderr = self.invoke(*args)
        self.assertEqual((status, result.get("status")), (1, "failed"), result)
        self.assertEqual([row["code"] for row in result["refusals"]], [code])
        return result["refusals"][0]["detail"], stderr

    def test_read_only_proofs_compare_final_rows(self):
        table = self.tables["reading"]
        for args, controls in ((("--quick",), 0), ((), 1)):
            with self.subTest(args=args):
                valid = render([self.expected["reading"]])
                table.write_text(valid)
                status, result, _ = self.invoke(*args)
                self.assertEqual(status, 0, result)
                self.assertEqual(result["reading"]["proved"], 1)
                self.assertEqual(table.read_text(), valid)
                self.assertEqual(self.controls.call_count, controls)
                self.assertEqual(self.tests.call_count, controls)
                self.assertEqual(self.product.call_count, controls)
                for stale in (render([]), render([dict(self.expected["reading"], status=CLAIM)])):
                    table.write_text(stale)
                    detail, stderr = self.assert_refusal("TABLE-STALE", *args)
                    self.assertEqual(detail, "Generated table differs for reading")
                    self.assertIn("--- api/crates/station/formal/coverage.tsv\n", stderr)
                    self.assertIn("+++ api/crates/station/formal/coverage.tsv (generated)\n", stderr)
                    self.assertEqual(table.read_text(), stale)
                    self.proofs.assert_called_once()
                    self.assertEqual(self.controls.call_count, controls)
                    self.product.assert_not_called()

    def test_explicit_logic_is_checked_independently_of_the_saved_table(self):
        canonical = self.tables["reading"]
        logic = self.checkout.root / "logic.tsv"
        valid, stale = render([self.expected["reading"]]), render([])
        for args in (("--quick",), ()):
            with self.subTest(args=args):
                canonical.write_text(valid)
                logic.write_text(valid)
                self.assertEqual(self.invoke(*args, "--logic", str(logic))[0], 0)
                logic.write_text(stale)
                self.assert_refusal("TABLE-LOGIC", *args, "--logic", str(logic))
                canonical.write_text(stale)
                self.assert_refusal("TABLE-LOGIC", *args, "--logic", str(canonical))
                logic.write_text(valid)
                self.assert_refusal("TABLE-STALE", *args, "--logic", str(logic))
                self.assertEqual(canonical.read_text(), stale)
                self.assertEqual(logic.read_text(), valid)

    def test_static_modes_compare_obligations_without_running_proofs(self):
        table = self.tables["reading"]
        for option in ("--audit-only", "--drift"):
            with self.subTest(option=option):
                table.write_text(render([self.expected["reading"]]))
                self.assertEqual(self.invoke(option)[0], 0)
                table.write_text(render([]))
                self.assert_refusal("TABLE-STALE", option)
                self.proofs.assert_not_called()
                self.controls.assert_not_called()
                self.product.assert_not_called()

    def test_named_read_only_package_requires_its_canonical_table(self):
        table = self.tables["reading"]
        table.rename(table.with_name("other.tsv"))
        for args in (("--quick",), ()):
            with self.subTest(args=args):
                detail, stderr = self.assert_refusal("TABLE-STALE", "--crate", "reading", *args)
                self.assertEqual(detail, "Generated table differs for reading")
                self.assertIn("+++ api/crates/station/formal/coverage.tsv (generated)\n", stderr)
                self.assertFalse(table.exists())

    def test_write_refreshes_a_stale_table_after_controls_pass(self):
        table = self.tables["reading"]
        stale = render([])
        table.write_text(stale)
        with patch.object(proof_pipeline.engine, "negative",
                          side_effect=Refusal("PROOF-NEG-NOT-REJECTED", "fixture control")):
            self.assert_refusal("PROOF-NEG-NOT-REJECTED", "--write")
        self.assertEqual(table.read_text(), stale)
        status, result, _ = self.invoke("--write", "--logic", str(table))
        self.assertEqual(status, 0, result)
        self.assertEqual(result["reading"]["proved"], 1)
        self.assertEqual(table.read_text(), render([self.expected["reading"]]))
        self.controls.assert_called_once()
        self.tests.assert_called_once_with({"reading_case"})
        self.product.assert_not_called()

    def test_write_checks_an_independent_logic_input_before_publication(self):
        canonical = self.tables["reading"]
        reference = self.checkout.root / "logic.tsv"
        stale = render([])
        valid = render([self.expected["reading"]])
        canonical.write_text(stale)
        inode = canonical.stat().st_ino
        args = ("--write", "--crate", "reading", "--logic", str(reference))

        self.assert_refusal("INPUT-MISSING", *args)
        self.assertEqual((canonical.read_text(), canonical.stat().st_ino), (stale, inode))
        reference.write_text(stale)
        self.assert_refusal("TABLE-LOGIC", *args)
        self.assertEqual((canonical.read_text(), canonical.stat().st_ino), (stale, inode))

        reference.write_text(valid)
        status, result, _ = self.invoke(*args)
        self.assertEqual(status, 0, result)
        self.assertEqual(canonical.read_text(), valid)
        self.assertNotEqual(canonical.stat().st_ino, inode)

    def test_write_checks_staged_bytes_if_logic_names_the_canonical_table(self):
        canonical = self.tables["reading"]
        saved = canonical.read_bytes()
        inode = canonical.stat().st_ino
        invalid = render([])
        with patch("generate.render", return_value=invalid):
            self.assert_refusal("TABLE-LOGIC", "--write", "--crate", "reading", "--logic", str(canonical))
        self.assertEqual((canonical.read_bytes(), canonical.stat().st_ino), (saved, inode))
        self.assertFalse(list(canonical.parent.glob(".coverage-*")))

    def test_proof_failure_takes_precedence_over_table_comparison(self):
        self.tables["reading"].write_text(render([]))
        with patch.object(proof_pipeline.engine, "verify"):
            self.assert_refusal("PROOF-MISSING", "--quick")
        self.controls.assert_not_called()
        self.product.assert_not_called()

    def test_checks_registered_proof_consumers_through_the_real_selector(self):
        self.add_proof_consumers()
        self.add_package("logger", "logs", "reading")
        logger = self.tables["logger"]
        logger.rename(logger.with_name("held.tsv"))
        for named in ((), ("--crate", "reading")):
            for mode in ((), ("--quick",), ("--audit-only",), ("--drift",)):
                with self.subTest(named=named, mode=mode):
                    args = (*named, *mode)
                    status, result, _ = self.invoke(*args)
                    self.assertEqual(status, 0, result)
                    self.assertEqual(set(result), {"reading", "display", "history"})
                    self.assertEqual(self.proofs.call_count, 0 if mode in (("--audit-only",), ("--drift",)) else 3)
                    self.assertEqual(self.controls.call_count, 0 if mode else 3)
                    self.assertEqual(self.product.call_count, 0 if mode else 1)
                    if not mode:
                        selected = self.product.call_args.args[1]
                        self.assertEqual(selected.crates, ["reading"] if named else ["display", "history", "reading"])
                        self.assertEqual(selected.affected, ["display", "history", "logger", "reading"])
                        self.assertEqual(self.tests.call_count, len(selected.crates))

    def test_checks_canonical_coverage_of_direct_and_transitive_consumers(self):
        self.add_proof_consumers()
        for name in ("display", "history"):
            table = self.tables[name]
            valid = table.read_bytes()
            relative = table.relative_to(self.checkout.root).as_posix()
            for missing in (False, True):
                if missing:
                    table.rename(table.with_name("held.tsv"))
                else:
                    table.write_text(render([]))
                for named in ((), ("--crate", "reading")):
                    for mode in ((), ("--quick",), ("--audit-only",), ("--drift",)):
                        with self.subTest(consumer=name, missing=missing, named=named, mode=mode):
                            detail, stderr = self.assert_refusal("TABLE-STALE", *named, *mode)
                            self.assertEqual(detail, f"Generated table differs for {name}")
                            self.assertIn(f"+++ {relative} (generated)\n", stderr)
                            self.product.assert_not_called()
                            self.assertEqual(table.exists(), not missing)
                            if not missing:
                                self.assertEqual(table.read_text(), render([]))
                table.write_bytes(valid)

    def test_logic_compares_only_the_legacy_root_even_with_proof_consumers(self):
        self.add_proof_consumers()
        canonical = self.tables["reading"]
        logic = self.checkout.root / "logic.tsv"
        history = self.tables["history"]
        valid_history = history.read_bytes()
        for mode in ((), ("--quick",), ("--audit-only",), ("--drift",)):
            with self.subTest(mode=mode):
                args = ("--crate", "reading", *mode)
                if mode in (("--audit-only",), ("--drift",)):
                    logic.write_text(render([dict(self.expected["reading"], status=CLAIM)]))
                    reference = logic
                    self.assert_refusal("TABLE-LOGIC", *args, "--logic", str(canonical))
                else:
                    reference = canonical
                status, result, _ = self.invoke(*args, "--logic", str(reference))
                self.assertEqual(status, 0, result)
                self.assert_refusal("TABLE-LOGIC", *args, "--logic", str(history))
                self.assert_refusal("CLI-OPTIONS", *mode, "--logic", str(reference))
                history.write_text(render([]))
                try:
                    self.assert_refusal("TABLE-STALE", *args, "--logic", str(reference))
                finally:
                    history.write_bytes(valid_history)

    def test_default_logic_selection_does_not_make_a_missing_consumer_a_root(self):
        self.add_proof_consumers()
        for name in ("display", "history"):
            table = self.tables[name]
            table.rename(table.with_name("held.tsv"))
        detail, _ = self.assert_refusal("TABLE-STALE", "--quick", "--logic", str(self.tables["reading"]))
        self.assertEqual(detail, "Generated table differs for display")

    def test_write_refuses_linked_coverage_before_replacing_explicit_roots(self):
        self.add_proof_consumers()
        source, display, history = (self.tables[name] for name in ("reading", "display", "history"))
        stale = render([])
        source.write_text(stale)
        history.write_text(stale)
        self.assert_refusal("TABLE-STALE", "--write", "--crate", "reading")
        self.assertEqual(source.read_text(), stale)
        self.assertEqual(history.read_text(), stale)
        history.rename(history.with_name("held.tsv"))
        for names in ((), ("--crate", "reading")):
            with self.subTest(names=names):
                self.assert_refusal("TABLE-STALE", "--write", *names)
                self.assertEqual(source.read_text(), stale)
                self.assertFalse(history.exists())
                self.product.assert_not_called()

        display_before = display.stat()
        status, result, _ = self.invoke("--write", "--crate", "reading", "--crate", "history")
        self.assertEqual(status, 0, result)
        self.assertEqual(set(result), {"reading", "display", "history"})
        for name, table in (("reading", source), ("history", history)):
            self.assertEqual(table.read_text(), render([self.expected[name]]))
        self.assertEqual(display.stat().st_ino, display_before.st_ino)
        self.product.assert_not_called()

    def test_invalid_proof_import_registration_refuses_legacy_write(self):
        self.add_proof_consumers()
        registration = self.tables["history"].with_name("imports.json")
        data = json.loads(registration.read_text())
        data["imports"] *= 2
        registration.write_text(json.dumps(data))
        source = self.tables["reading"]
        stale = render([])
        source.write_text(stale)
        detail, _ = self.assert_refusal("INPUT-FORMAT", "--write", "--crate", "reading")
        self.assertIn("duplicate dependency alias", detail)
        self.assertEqual(source.read_text(), stale)
        self.proofs.assert_not_called()

    def test_registered_acceptance_still_rejects_an_inherited_unmarked_function(self):
        crate = self.tables["reading"].parents[1]
        body = "pub fn label() {}"
        with (crate / "src/lib.rs").open("a") as source:
            source.write(body + "\n")
        self.inventories["reading"].functions["label"] = Function("lib.rs", 3, 3, 3, body, line=3)
        self.tables["reading"].write_text(render([
            dict(self.expected["reading"], function="label", status="unmarked", kind="", predicate="",
                 reason="Inherited without a source marker", decision="Source marker missing",
                 client="", control="", boundary="", category="unmarked"),
            self.expected["reading"],
        ]))
        status, result, _ = self.invoke("--quick")
        self.assertEqual(status, 0, result)
        self.assertEqual(result["reading"]["unmarked"], 1)
        with self.accepted.open("a") as registry:
            registry.write("reading\tcargo nextest run -p reading --test boundary --locked\t1\t-\n")
        self.assert_refusal("ACCEPT-OPEN", "--quick")
        self.proofs.assert_not_called()
