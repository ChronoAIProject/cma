"""Exercise both CLI writers with locked library units and offline tool receipts."""

from contextlib import nullcontext, redirect_stderr, redirect_stdout
import errno
from io import StringIO
import json
import os
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import cargo_inputs
import cli
from context import Checkout
from generate import render
from inventory import Function, Inventory
import proof_engine
from proof_pipeline import Session
from refusals import Refusal


BODY = "pub fn value() -> u8 { 7 }"
SPEC = "pub open spec fn expected() -> u8 { 7 }"
RULE = "ensures expected() == result"
GRAPH = {"seed": {}, "spare": {}, "bridge": {"input": "seed"},
         "tail": {"link": "bridge"}, "view": {"sample": "seed", "other": "spare"}}


class ExportRefresh(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.checkout = Checkout(root / "current/.agents/skills/verify")
        self.base = root / "previous"
        api = self.checkout.api
        (api / "formal").mkdir(parents=True)
        (api / "formal/accepted.tsv").write_text("crate\tboundary-test\tproved\tmodels\n")
        (api / "formal/product-inputs.json").write_text(
            '{"shared_paths":[],"test_programs":[],"image_packages":{}}')
        self.tables = {}
        self.expected = {}
        self.ids = {name: index for index, name in enumerate(GRAPH, 1)}
        self.features = {}
        self.rustflags = {}
        self.profile_debug = {}
        self.calls = []
        self.failure = None
        self.different_replay = None
        for name in GRAPH:
            self.create_package(name)
        shutil.copytree(api, self.base / "api")
        self.packages = self.members(api)
        self.previous = self.members(self.base / "api")
        for owner, method, stub in (
            (Checkout, "metadata", lambda: self.packages),
            (Checkout, "revision", lambda revision: revision),
            (Checkout, "git", self.git),
            (cargo_inputs, "locked_workspace", self.locked),
            (cargo_inputs, "cargo", self.build),
            (proof_engine, "compile_inventory", self.inventory),
            (proof_engine, "run", self.verifier),
        ):
            self.enterContext(patch.object(owner, method, side_effect=stub))
        for path, value in (
            ("scope.snapshot", nullcontext(self.base)),
            ("scope.previous_packages", self.previous),
            ("proof_pipeline.snapshot", nullcontext(self.base)),
            ("proof_pipeline.previous_packages", self.previous),
            ("scope.literal_reads", set()),
            ("models.selection", ([], [], [])),
            ("registered_checks.plan", {name: ([], []) for name in ("agreement", "exploration", "locks")}),
            ("proof_pipeline.selection_index", nullcontext({})),
            ("proof_pipeline.check_body", None),
            ("proof_engine.check_body", None),
            ("proof_engine.conditions", None),
            ("proof_engine.audit_controls", None),
            ("nextest_evidence.ListOrRun.run", {"value_case"}),
        ):
            self.enterContext(patch(path, return_value=value))
        self.enterContext(patch("scope.changed", return_value=({"api/crates/seed/src/lib.rs"}, False)))

    def create_package(self, name):
        crate = self.checkout.api / "crates" / name
        for subdir in ("src", "formal/client", "formal/negative"):
            (crate / subdir).mkdir(parents=True)
        (crate / "src/lib.rs").write_text(f"// verus_keep_ghost\n{BODY}\n{SPEC}\n")
        (crate / "formal/client/client.rs").write_text(
            "proof fn check() {\n"
            "    assert(value() == expected()); // checks expected with check in value_case\n"
            "}\n")
        for kind, line, source in (("body", 2, BODY), ("definition", 3, SPEC)):
            (crate / f"formal/negative/expected-{kind}.patch").write_text(
                f"--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n"
                f"-{source}\n+{source.replace('7', '8')}\n")
        self.tables[name] = crate / "formal/coverage.tsv"
        self.expected[name] = render([dict(function="value", file="lib.rs", decision=RULE,
            status="proved", reason="Contract: expected", predicate="expected", client="check",
            control="expected", category="proof", crates=name, kind="deciding", boundary="value_case")]).encode()
        self.tables[name].write_bytes(self.expected[name])
        if GRAPH[name]:
            self.register(name)

    def register(self, name):
        imports = [dict(caller=name, caller_kind="lib", alias=alias, package=producer,
                        version="0.1.0", library=producer, crate_types=["lib"],
                        features=self.features.get((name, producer), []))
                   for alias, producer in GRAPH[name].items()]
        self.tables[name].with_name("imports.json").write_text(json.dumps(dict(schema=1, imports=imports)))

    def members(self, api):
        result = {}
        for name, aliases in GRAPH.items():
            crate = api / "crates" / name
            lib = dict(name=name, kind=["lib"], crate_types=["lib"], edition="2021",
                       src_path=str(crate / "src/lib.rs"))
            test = dict(name="boundary", kind=["test"], crate_types=["bin"],
                        src_path=str(crate / "tests/boundary.rs"))
            result[name] = dict(name=name, id=f"fixture:{name}", version="0.1.0",
                manifest_path=str(crate / "Cargo.toml"), targets=[lib, test], dependencies=[
                    dict(name=parent, rename=alias, path=str(crate.parent / parent))
                    for alias, parent in aliases.items()])
        return result

    def git(self, command, *_args, **_kwargs):
        self.assertIn(command, ("ls-files", "ls-tree"))
        root = self.base if command == "ls-tree" else self.checkout.root
        files = [p.relative_to(root).as_posix() for p in (root / "api").rglob("*") if p.is_file()]
        return SimpleNamespace(stdout="\0".join(files) + "\0")

    def locked(self, workspace, api, name, *, base_revision=None):
        members = self.previous if base_revision else self.packages
        nodes = [dict(id=members[name]["id"], deps=[
            dict(name=alias, pkg=members[dep]["id"], dep_kinds=[{"kind": None}])
            for alias, dep in aliases.items()]) for name, aliases in GRAPH.items()]
        metadata = dict(workspace_root=str(workspace), workspace_members=[p["id"] for p in members.values()],
                        packages=list(members.values()), build_directory=str(workspace / "build"),
                        resolve=dict(nodes=nodes))
        return metadata, "host", "host"

    def build(self, workspace, api, *args, base_revision=None, **_kwargs):
        self.assertEqual(args[:2], ("build", "-p"))
        root = args[2].split(":")[1]
        members = self.previous if base_revision else self.packages
        active = {name: [] if base_revision else self.features.get((root, name), []) for name in GRAPH}
        fingerprints = {name: self.ids[name] + (len(GRAPH) if active[name] else 0) for name in GRAPH}
        profile = dict(test=False, opt_level="0", debuginfo=0, debug_assertions=True, overflow_checks=True)
        artifacts = []
        for name, aliases in GRAPH.items():
            package = members[name]
            features = active[name]
            unit = workspace / "build/debug/build" / name / ("variant" if features else "unit")
            output = unit / "out" / f"lib{name}.rlib"
            output.parent.mkdir(parents=True, exist_ok=True)
            output.write_bytes(b"fixture library")
            marker = unit / "fingerprint" / f"lib-{name}"
            marker.parent.mkdir(exist_ok=True)
            marker.write_text(fingerprints[name].to_bytes(8, "little").hex())
            rustflags = [] if base_revision else self.rustflags.get((root, name), [])
            marker.with_suffix(".json").write_text(json.dumps(dict(features=json.dumps(features), rustflags=rustflags,
                deps=[[0, alias, False, fingerprints[parent]] for alias, parent in aliases.items()])))
            debug_assertions = True if base_revision else self.profile_debug.get((root, name), True)
            artifacts.append(dict(reason="compiler-artifact", package_id=package["id"],
                                  manifest_path=package["manifest_path"], target=package["targets"][0],
                                  features=features, filenames=[str(output)],
                                  profile=dict(profile, debug_assertions=debug_assertions)))
        return "\n".join(map(json.dumps, [*artifacts, dict(reason="build-finished", success=True)]))

    def inventory(self, crate, target):
        name = target.env["CARGO_PKG_NAME"]
        self.calls.append(name)
        fn = Function("lib.rs", 2, 2, 2, BODY, statement=RULE, predicate="expected",
                      line=2, choice=True, path="src/lib.rs")
        if (name, self.calls.count(name)) == self.different_replay:
            fn.docs = "Rule — alternate result"
        return Inventory(functions={"value": fn}, specs={"expected": Function("lib.rs", 3, 3, 3, SPEC)})

    def verifier(self, work, params, expect=None, inspect=False, extra_env=None):
        name = extra_env["CARGO_PKG_NAME"]
        if inspect:
            (Path(params[-1]) / "crate.vir").write_text("fixture")
            return {}
        if expect:
            function = "client::check" if expect[0] == "assertion failed" else "value"
            if self.failure == (name, "control"):
                raise Refusal("PROOF-NEG-NOT-REJECTED", "missing control rejection")
            functions = [function]
        elif "--export" in params:
            if self.failure != (name, "library"):
                (work / f"lib{name}.rlib").write_bytes(b"verified library")
            if self.failure != (name, "export"):
                (work / "product.vir").write_bytes(b"verified export")
            functions = ["value"]
        elif "formal_consumer" in params:
            functions = [] if self.failure == (name, "client") else ["check"]
        else:
            functions = ["value", "client::check"]
        return {"verification-results": {"is-verifying-entire-crate": True,
                "success": not expect, "errors": int(bool(expect))},
                "times-ms": {"smt": {"smt-run-module-times": [{"function-breakdown": [
                    {"def-path": fn, "success": not expect, "mode:": "exec"} for fn in functions]}]}}}

    def state(self):
        return {name: (path.read_bytes(), path.stat().st_ino) if path.exists() else None
                for name, path in self.tables.items()}

    def invoke(self, *args, writes=(), refusal=None):
        before = self.state()
        self.calls.clear()
        out = StringIO()
        with redirect_stdout(out), redirect_stderr(StringIO()):
            status = cli.main(self.checkout.skill, [*args, "--json"])
        result = json.loads(out.getvalue())
        codes = [row["code"] for row in result.get("refusals", [])]
        self.assertEqual(set(codes), {refusal} if refusal else set(), result)
        self.assertEqual(status, 1 if refusal else 0, result)
        for name, current in self.state().items():
            if name in writes:
                self.assertEqual(current[0], self.expected[name])
                self.assertNotEqual(current, before[name])
            else:
                self.assertEqual(current, before[name])
        return result

    def test_named_and_default_refresh(self):
        self.tables["seed"].write_bytes(b"stale")
        self.invoke("compat", "--write", "--crate", "seed", writes=["seed"])
        self.assertGreater(self.calls.count("seed"), 3)
        self.tables["bridge"].unlink()
        self.invoke("compat", "--write", "--crate", "bridge", writes=["bridge"])
        self.tables["bridge"].write_bytes(b"stale")
        self.tables["seed"].unlink()
        self.invoke("compat", "--write", "--crate", "seed", "--crate", "bridge", writes=["seed", "bridge"])
        # The bridge's import runs before the independent seed inventory.
        self.assertEqual(self.calls[:3], ["seed", "bridge", "seed"])
        self.tables["seed"].write_bytes(b"stale")
        self.invoke("compat", "--write", writes=GRAPH)

    def test_comparison_writes_only_direct_roots(self):
        self.tables["seed"].unlink()
        args = ("check", "--base", "base", "--phase", "proofs")
        self.invoke(*args, refusal="TABLE-STALE")
        result = self.invoke(*args, "--write", writes=["seed"])
        self.assertEqual(result["selection"]["crates"], ["seed"])
        self.assertEqual(result["selection"]["proof_dependents"], ["bridge", "tail", "view"])
        self.tables["seed"].write_bytes(b"stale")
        self.tables["bridge"].unlink()
        self.invoke(*args, "--write", "--crate", "bridge", writes=["bridge", "seed"])

    def test_comparison_keeps_the_base_read_only(self):
        prior = self.base / "api/crates/seed/formal/coverage.tsv"
        prior.write_bytes(render([]).encode())
        self.tables["seed"].write_bytes(b"stale")
        self.invoke("check", "--base", "base", "--phase", "proofs", "--write", refusal="TABLE-STALE")
        self.assertEqual(prior.read_bytes(), render([]).encode())

    def test_full_comparison_waits_for_later_phases(self):
        self.tables["seed"].write_bytes(b"stale")
        args = ("check", "--base", "base", "--write")
        with (patch("boundary_pipeline.plan", return_value=[]),
              patch("pipeline.boundaries", return_value={}),
              patch("nextest_evidence.ListOrRun.list", return_value={"value_case"}),
              patch.object(Session, "mutation", return_value={}),
              patch("product.run", side_effect=Refusal("BUILD-FAILED", "late failure")) as product):
            self.invoke(*args, refusal="BUILD-FAILED")
            product.assert_called_once()
            product.side_effect = None
            product.return_value = {}
            result = self.invoke(*args, writes=["seed"])
        phases = {phase["id"]: phase["status"] for phase in result["phases"]}
        self.assertEqual([phases[name] for name in ("inventory", "proofs", "product")], ["passed"] * 3)

    def test_missing_or_changed_final_evidence_stops_publication(self):
        self.tables["seed"].write_bytes(b"stale")
        self.tables["bridge"].write_bytes(b"stale")
        original = Session.write

        def incomplete(session):
            if missing:
                session.prepared.pop("seed")
            else:
                session.prepared["seed"].rows[0]["decision"] += " "
            original(session)

        with patch.object(Session, "write", incomplete):
            for missing, code in ((True, "PROOF-MISSING"), (False, "TABLE-STALE")):
                with self.subTest(missing=missing):
                    self.invoke("compat", "--write", "--crate", "seed", "--crate", "bridge", refusal=code)

    def test_stale_unselected_tables_and_read_only_calls_stay_strict(self):
        self.tables["seed"].write_bytes(b"stale")
        for mode in ((), ("--quick",), ("--drift",), ("--audit-only",)):
            self.invoke("compat", "--crate", "seed", *mode, refusal="TABLE-STALE")
        for name in ("spare", "tail", "view", "bridge"):
            with self.subTest(name=name):
                self.tables[name].write_bytes(b"stale")
                self.invoke("compat", "--write", "--crate", "seed", refusal="TABLE-STALE")
                self.invoke("check", "--base", "base", "--phase", "proofs", "--write", refusal="TABLE-STALE")
                self.tables[name].write_bytes(self.expected[name])
        self.tables["seed"].unlink()
        self.invoke("compat", "--write", refusal="TABLE-STALE")
        self.invoke("compat", "--write", "--crate", "bridge", refusal="TABLE-STALE")

    def test_conflicting_features_and_missing_proof_inputs_block_the_batch(self):
        args = ("compat", "--write", "--crate", "seed", "--crate", "bridge")
        self.tables["seed"].write_bytes(b"stale")
        self.tables["bridge"].write_bytes(b"stale")
        for failure, code in (("control", "PROOF-NEG-NOT-REJECTED"), ("client", "PROOF-CLIENT"),
                              ("library", "PROOF-MISSING"), ("export", "PROOF-MISSING")):
            with self.subTest(failure=failure):
                self.failure = ("seed", failure)
                self.invoke(*args, refusal=code)
        self.failure = None
        self.features["view", "seed"] = ["alternate"]
        self.invoke(*args, refusal="BUILD-FAILED")
        self.register("view")
        comparison = ("check", "--base", "base", "--phase", "proofs", "--write")
        self.invoke(*args, refusal="TABLE-STALE")
        self.invoke(*comparison, refusal="TABLE-STALE")
        # The standalone build can set the same cfg without Cargo activating
        # the corresponding feature. The locked Cargo features still differ.
        for root in GRAPH.keys() - {"view"}:
            self.rustflags[root, "seed"] = ['--cfg=feature="alternate"']
        self.invoke(*args, refusal="TABLE-STALE")
        self.invoke(*comparison, refusal="TABLE-STALE")
        self.rustflags.clear()
        self.features.clear()
        self.register("view")
        self.invoke(*args, writes=["bridge", "seed"])

    def test_write_compares_effective_feature_cfgs_from_each_cargo_unit(self):
        roots = ("--crate", "bridge", "--crate", "seed")
        cfg = 'feature="extra_cfg"'
        for entry in (("compat",), ("check", "--base", "base", "--phase", "proofs")):
            for flags in (["--cfg", cfg], [f"--cfg={cfg}"]):
                with self.subTest(entry=entry, flags=flags):
                    for name in ("seed", "bridge"):
                        self.tables[name].write_bytes(b"stale")
                    self.rustflags.clear()
                    self.rustflags["view", "seed"] = flags
                    self.invoke(*entry, "--write", *roots, refusal="TABLE-STALE")
                    for root in GRAPH.keys() - {"view"}:
                        self.rustflags[root, "seed"] = ["--cfg", cfg]
                    self.invoke(*entry, "--write", *roots, writes=["bridge", "seed"])

    def test_write_compares_nonfeature_cfgs_from_nested_imports(self):
        roots = ("--crate", "bridge", "--crate", "seed")
        for entry in (("compat",), ("check", "--base", "base", "--phase", "proofs")):
            for cfg, equivalent, different in (
                ("fixture_enabled", "fixture_enabled", "fixture_disabled"),
                ('layout="a=b"', 'layout = "a=b"', 'layout="a=b "'),
            ):
                with self.subTest(entry=entry, cfg=cfg):
                    for name in ("seed", "bridge"):
                        self.tables[name].write_bytes(b"stale")
                    self.rustflags.clear()
                    # The extra cfg appears only in tail's replay of seed through bridge.
                    self.rustflags["tail", "seed"] = [f"--cfg={cfg}"]
                    self.invoke(*entry, "--write", *roots, refusal="TABLE-STALE")
                    for root in ("bridge", "seed", "view"):
                        self.rustflags[root, "seed"] = ["--cfg", equivalent, f"--cfg={cfg}"]
                    self.rustflags["tail", "seed"] += ["--check-cfg=cfg(fixture_unused)"]
                    self.invoke(*entry, "--write", *roots, writes=["bridge", "seed"])
                    self.rustflags["tail", "seed"][0] = f"--cfg={different}"
                    self.invoke(*entry, "--write", *roots, refusal="TABLE-STALE")

    def test_write_compares_profile_cfgs_from_nested_imports(self):
        roots = ("--crate", "bridge", "--crate", "seed")
        for entry in (("compat",), ("check", "--base", "base", "--phase", "proofs")):
            for enabled in (False, True):
                with self.subTest(entry=entry, debug_assertions=enabled):
                    for root in ("bridge", "seed", "view"):
                        self.profile_debug[root, "seed"] = enabled
                    self.profile_debug["tail", "seed"] = not enabled
                    self.tables["seed"].unlink(missing_ok=True)
                    self.invoke(*entry, "--write", *roots, refusal="TABLE-STALE")
                    self.profile_debug["tail", "seed"] = enabled
                    self.invoke(*entry, "--write", *roots, writes=["bridge", "seed"])

    def test_write_rolls_back_if_interrupted_after_a_rename(self):
        roots = ("--crate", "bridge", "--crate", "seed")
        replace = os.replace
        for entry in (("compat",), ("check", "--base", "base", "--phase", "proofs")):
            for name in ("bridge", "seed"):
                with self.subTest(entry=entry, interrupted=name):
                    self.tables["bridge"].write_bytes(b"stale bridge")
                    self.tables["seed"].write_bytes(b"stale seed")
                    if name == "seed":
                        self.tables[name].unlink()
                    before = self.state()
                    interrupt = KeyboardInterrupt()

                    def interrupt_after_rename(source, destination):
                        replace(source, destination)
                        if destination == self.tables[name] and not source.name.endswith(".original"):
                            self.assertEqual(destination.read_bytes(), self.expected[name])
                            raise interrupt

                    args = (*entry, "--write", *roots)
                    with (patch("generate.os.replace", side_effect=interrupt_after_rename),
                          self.assertRaises(KeyboardInterrupt) as caught):
                        self.invoke(*args)
                    self.assertIs(caught.exception, interrupt)
                    self.assertEqual(self.state(), before)
                    self.assertFalse(list(self.checkout.api.rglob(".coverage-*")))
                    self.invoke(*args, writes=["bridge", "seed"])

    def test_failed_replacement_keeps_an_independent_destination(self):
        roots = ("--crate", "bridge", "--crate", "seed")
        replace = os.replace
        for entry in (("compat",), ("check", "--base", "base", "--phase", "proofs")):
            for renamed in (False, True):
                with self.subTest(entry=entry, renamed=renamed):
                    table = self.tables["seed"]
                    table.unlink(missing_ok=True)
                    independent = table.with_name("independent.tsv")
                    independent.write_bytes(b"independent table\n")
                    before = self.state()
                    before["seed"] = (independent.read_bytes(), independent.stat().st_ino)

                    def fail_replace(source, destination):
                        if destination != table:
                            return replace(source, destination)
                        if renamed:
                            replace(source, destination)
                        replace(independent, destination)
                        raise OSError(errno.EIO, "fixture replacement fault", destination)

                    stdout, stderr = StringIO(), StringIO()
                    with (patch("generate.os.replace", side_effect=fail_replace),
                          redirect_stdout(stdout), redirect_stderr(stderr)):
                        status = cli.main(self.checkout.skill, [*entry, "--write", *roots, "--json"])
                    self.assertEqual(status, 1)
                    refusal, = json.loads(stdout.getvalue())["refusals"]
                    self.assertIn("fixture replacement fault", refusal["detail"])
                    self.assertEqual(self.state(), before)
                    self.assertFalse(list(self.checkout.api.rglob(".coverage-*")))

    def test_base_coverage_cannot_be_a_symlink(self):
        previous = self.base / "api/crates/seed/formal/coverage.tsv"
        foreign = self.base / "api/crates/spare/formal/other.tsv"
        previous.rename(foreign)
        previous.symlink_to(foreign)
        self.tables["seed"].write_bytes(b"stale")
        self.invoke("check", "--base", "base", "--phase", "proofs", "--write", refusal="TABLE-LOCATION")
        self.assertEqual(previous.readlink(), foreign)
        self.assertEqual(foreign.read_bytes(), self.expected["seed"])

    def test_outer_package_cannot_publish_in_a_nested_members_directory(self):
        table = self.tables["seed"]
        child = table.parents[1] / "component"
        child.mkdir()
        nested = child / "formal"
        table.parent.rename(nested)
        table.parent.symlink_to(nested, target_is_directory=True)
        self.packages["component"] = dict(
            name="component", id="fixture:component", version="0.1.0",
            manifest_path=str(child / "Cargo.toml"), targets=[], dependencies=[])
        (nested / table.name).write_bytes(b"independent nested member table\n")

        for absent in (False, True):
            if absent:
                table.unlink()
            for writer in (("compat",), ("check", "--base", "base", "--phase", "proofs")):
                with self.subTest(writer=writer, absent=absent):
                    self.invoke(*writer, "--write", "--crate", "seed", refusal="TABLE-LOCATION")
                    self.assertEqual(table.parent.readlink(), nested)

    def test_package_local_directory_alias_accepts_a_written_table_on_retry(self):
        table = self.tables["seed"]
        directory = table.parents[1] / "table-store"
        table.parent.rename(directory)
        table.parent.symlink_to(directory, target_is_directory=True)
        table.unlink()

        for entry in (("compat",), ("check", "--base", "base", "--phase", "proofs")):
            with self.subTest(entry=entry):
                self.invoke(*entry, "--write", "--crate", "seed", writes={"seed"})
                self.invoke(*entry, "--write", "--crate", "seed", writes={"seed"})
                self.assertEqual(table.parent.readlink(), directory)

    def test_each_replay_must_match_even_when_later_replays_agree(self):
        self.tables["seed"].write_bytes(b"stale")
        args = ("compat", "--write", "--crate", "seed")
        self.invoke(*args, writes=["seed"])
        # One independent inventory and three replays per import path
        # (inventory, proof, negative controls), including seed via bridge.
        self.assertEqual(self.calls.count("seed"), 10)
        self.tables["seed"].write_bytes(b"stale")
        for replay in range(2, 11):
            with self.subTest(replay=replay):
                self.different_replay = ("seed", replay)
                self.invoke(*args, refusal="TABLE-STALE")
        self.different_replay = None
        self.invoke(*args, writes=["seed"])
