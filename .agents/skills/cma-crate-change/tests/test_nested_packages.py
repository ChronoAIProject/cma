"""Regression checks for nested Cargo product packages."""

import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from inventory import Inventory
from proof_pipeline import Session
from refusals import Refusal
from scope import Graph, Selection, select


class NestedPackages(unittest.TestCase):
    def test_inventory_uses_the_current_and_snapshot_workspace_manifests(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            api = root / "current/api"
            snapshot = root / "snapshot"
            current = api / "crates/parent/child"
            previous = snapshot / "api/crates/parent/child"

            def cargo_messages(crate, workspace):
                identity = f"path+{crate.as_uri()}#0.1.0"
                target = {"name": "child", "src_path": str(crate / "src/lib.rs"),
                          "kind": ["lib"], "crate_types": ["lib"], "edition": "2021"}
                package = {"name": "child", "version": "0.1.0", "id": identity,
                           "manifest_path": str(crate / "Cargo.toml"), "targets": [target]}
                metadata = {"packages": [package], "workspace_root": str(workspace),
                            "workspace_members": [identity],
                            "resolve": {"nodes": [{"id": identity, "deps": []}]}}
                artifact = {"reason": "compiler-artifact", "package_id": identity, "target": target,
                            "features": [], "filenames": []}
                return package, json.dumps(metadata), json.dumps(artifact)

            candidate, candidate_metadata, candidate_build = cargo_messages(current, api)
            base, base_metadata, base_build = cargo_messages(previous, snapshot / "api")
            outputs = [base_metadata, base_build, candidate_metadata, candidate_build]
            results = [subprocess.CompletedProcess([], 0, output) for output in outputs]
            checkout = SimpleNamespace(api=api, root=api.parent)
            selected = Selection("base", "head", [], ["child"], ["child"], [], False, "fixture")
            session = Session(checkout, {"child": candidate}, selected, "crate-comparison")
            session.old_members = {"child": base}
            session.previous_tree = snapshot
            self.addCleanup(session.close)

            with (
                patch.object(session, "configure"),
                patch("cargo_inputs.subprocess.check_output", return_value="host: test-host\n"),
                patch("cargo_inputs.subprocess.run", side_effect=results) as cargo,
                patch("proof_pipeline.engine.inspect", return_value=Inventory()) as inventory,
            ):
                session.prepare()
            self.assertEqual(session.errors, [])
            self.assertEqual(cargo.call_count, 4)
            for call, subcommand, workspace, package in zip(
                cargo.call_args_list, ["metadata", "build"] * 2,
                [snapshot / "api"] * 2 + [api] * 2, [base] * 2 + [candidate] * 2,
            ):
                argv, = call.args
                self.assertEqual(argv[1], subcommand)
                self.assertEqual(argv[argv.index("--manifest-path") + 1], workspace / "Cargo.toml")
                self.assertEqual(call.kwargs["cwd"], api)
                if subcommand == "build":
                    self.assertEqual(argv[argv.index("-p") + 1], package["id"])
            self.assertEqual([call.args[0] for call in inventory.call_args_list], [previous, current])

    def test_ordinary_selection_uses_the_registered_owner_and_its_consumers(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            data = root / "skill/data"
            data.mkdir(parents=True)
            inputs = {"shared_paths": [], "test_programs": [], "image_packages": {}}
            (data / "product-inputs.json").write_text(json.dumps(inputs))
            checkout = SimpleNamespace(root=root, skill=data.parent, revision=lambda _: "head",
                                       git=lambda *a, **kw: SimpleNamespace(stdout=""))
            parent = "api/crates/parent"
            child = parent + "/child"
            packages = {name: {"manifest_path": str(root / directory / "Cargo.toml"),
                               "targets": [], "dependencies": []}
                        for name, directory in (("parent", parent), ("child", child),
                                                ("consumer", "api/crates/consumer"), ("other", "api/crates/other"))}
            packages["consumer"]["dependencies"] = [{"name": "child", "path": str(root / child)}]
            for path, owner, affected in (
                (parent + "/src/lib.rs", "parent", ["parent"]),
                (child + "/src/lib.rs", "child", ["child", "consumer"]),
                (child + "/tests/boundary.rs", "child", ["child", "consumer"]),
            ):
                with (
                    self.subTest(path=path),
                    patch("scope.changed", return_value=({path}, False)),
                    patch("scope.literal_reads", return_value=set()),
                ):
                    selected = select(checkout, packages, "base", [], "comparison")
                    self.assertEqual(selected.crates, [owner])
                    self.assertEqual(selected.affected, affected)
                    self.assertFalse(selected.full)

            graph = Graph(checkout, packages, inputs)
            self.assertEqual(graph.owner(child + "-extra/src/lib.rs"), "parent")
            packages["duplicate"] = dict(packages["child"])
            with self.assertRaisesRegex(Refusal, "Duplicate package directory") as error:
                Graph(checkout, packages, inputs)
            self.assertEqual(error.exception.code, "INPUT-FORMAT")
