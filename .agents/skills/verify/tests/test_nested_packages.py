"""Regression checks for nested Cargo product packages."""

import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from context import Checkout
from inventory import Inventory
from proof_pipeline import Session
from refusals import Refusal
from scope import Graph, Selection, literal_reads, select


class NestedPackages(unittest.TestCase):
    def test_inventory_uses_the_current_and_snapshot_workspace_manifests(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            api = root / "current/api"
            snapshot = root / "snapshot"
            current = api / "crates/parent/renamed"
            previous = snapshot / "api/crates/parent/original"

            def cargo_messages(crate, workspace):
                identity = f"path+{crate.as_uri()}#child@0.1.0"
                target = {"name": "component", "src_path": str(crate / "src/lib.rs"),
                          "kind": ["lib"], "crate_types": ["lib"], "edition": "2021"}
                package = {"name": "child", "version": "0.1.0", "id": identity,
                           "manifest_path": str(crate / "Cargo.toml"), "targets": [target]}
                build_dir = workspace / "target"
                unit = build_dir / "debug/build/child/unit"
                (unit / "out").mkdir(parents=True)
                (unit / "fingerprint").mkdir()
                output = unit / "out/libcomponent.rlib"
                output.touch()
                marker = unit / "fingerprint/lib-component"
                marker.write_text("0100000000000000")
                marker.with_suffix(".json").write_text(json.dumps({"deps": [], "features": "[]", "rustflags": []}))
                metadata = {"packages": [package], "workspace_root": str(workspace),
                            "build_directory": str(build_dir),
                            "workspace_members": [identity],
                            "resolve": {"nodes": [{"id": identity, "deps": []}]}}
                artifact = {"reason": "compiler-artifact", "package_id": identity, "target": target,
                            "profile": {"test": False, "debug_assertions": True, "overflow_checks": True},
                            "features": [], "filenames": [str(output)]}
                build = [artifact, {"reason": "build-finished", "success": True}]
                return package, json.dumps(metadata), "\n".join(map(json.dumps, build))

            candidate, candidate_metadata, candidate_build = cargo_messages(current, api)
            base, base_metadata, base_build = cargo_messages(previous, snapshot / "api")
            outputs = [base_metadata, base_build, candidate_metadata, candidate_build]
            results = [subprocess.CompletedProcess([], 0, output, stderr="") for output in outputs]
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
            for call, crate in zip(inventory.call_args_list, (previous, current)):
                target, = call.args[1]
                self.assertEqual(target.name, "component")
                self.assertEqual(target.env["CARGO_PKG_NAME"], "child")
                self.assertEqual(target.env["CARGO_MANIFEST_DIR"], str(crate))

    def test_manifest_relative_reads_of_nested_members_are_shared(self):
        with TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            parent = root / "api/crates/parent"
            child = parent / "child"
            (parent / "src").mkdir(parents=True)
            (child / "src").mkdir(parents=True)
            (parent / "src/lib.rs").write_text(
                'const FIRST: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/child/src/lib.rs"));\n'
                'const SECOND: &str = include_str!("../child/tests/fixture.rs");\n')
            (child / "src/lib.rs").write_text(
                'const SELF: &str = "crates/parent/child/src/local.rs";\n'
                'const LOCAL: &str = include_str!("../src/local.rs");\n'
                'const UP: &str = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/up.rs");\n')
            checkout = Checkout(root / ".agents/skills/verify")
            checkout.git("init", "-q")
            checkout.git("add", "--", "api/crates/parent/src/lib.rs", "api/crates/parent/child/src/lib.rs")
            tree = checkout.git("write-tree").stdout.strip()
            packages = {name: {"manifest_path": str(path / "Cargo.toml"), "targets": [], "dependencies": []}
                        for name, path in (("parent", parent), ("child", child))}
            graph = Graph(checkout, packages, {"test_programs": []})
            reads = literal_reads(checkout, tree, graph)
            self.assertIn("api/crates/parent/child/src/lib.rs", reads)
            self.assertIn("api/crates/parent/child/tests/fixture.rs", reads)
            self.assertNotIn("api/crates/parent/child/src/local.rs", reads)
            self.assertNotIn("api/crates/parent/src/local.rs", reads)
            self.assertIn("api/crates/parent/src/up.rs", reads)

    def test_literal_reads_preserve_prefixed_paths_punctuation_and_owner_filter(self):
        with TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            parent = root / "api/crates/parent"
            child_punct = parent / "child+v1"
            child_space = parent / "child one"
            other = root / "api/crates/other"
            nonmember = root / "api/crates/nonmember"
            for directory in (parent, child_punct, child_space, other, nonmember):
                (directory / "src").mkdir(parents=True)
            (parent / "src/sub").mkdir(parents=True)
            (parent / "src/lib.rs").write_text(
                'const A: &str = concat!(env!("REPO_ROOT"), "/api/crates/other/src/a.rs");\n'
                'const B: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/child+v1/src/a+b.rs"));\n'
                'const C: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/child one/src/c,d.rs"));\n'
                'const D: &str = "child+v1/src/joined.rs";\n'
                'const V: &str = "/child one/src/rev# 1.rs";\n'
                'const W: &str = "prefixcrates/other/src/w.rs";\n'
                'const X: &str = "prefixcrates/other/src/a,b.rs";\n'
                'const Y: &str = "file:///repo/api/crates/other/src/two words.rs";\n'
                '// "See crates/other/src/first.rs and crates/other/src/second.rs."\n'
                'const EXTRA: &str = "crates/other/src_extra/foo.rs";\n'
                'const SUFFIX: &str = "crates/other/src(1)/foo.rs";\n'
                'const TESTS: &str = "crates/other/tests,old/foo.rs";\n'
                'const ESCAPE: &str = "/child+v1/src/../../..";\n'
            )
            inventory = parent / "tests/fixtures/public-contract-inventory.json"
            inventory.parent.mkdir(parents=True)
            inventory.write_text(json.dumps({
                "one": "api/crates/other/src/with space.rs# explanation",
                "two": "api/crates/other/src/with,comma.rs # explanation",
            }))
            (parent / "src/sub/mod.rs").write_text(
                'const E: &str = "prefix/../../../other/src/e.rs";\n'
            )
            (nonmember / "src/lib.rs").write_text(
                'const F: &str = "api/crates/other/src/f.rs";\n'
            )
            checkout = Checkout(root / ".agents/skills/verify")
            checkout.git("init", "-q")
            staged = [
                "api/crates/parent/src/lib.rs",
                "api/crates/parent/src/sub/mod.rs",
                inventory.relative_to(root).as_posix(),
                "api/crates/nonmember/src/lib.rs",
            ]
            checkout.git("add", "--", *staged)
            tree = checkout.git("write-tree").stdout.strip()
            packages = {
                name: {"manifest_path": str(path / "Cargo.toml"), "targets": [], "dependencies": []}
                for name, path in (
                    ("parent", parent),
                    ("child-punct", child_punct),
                    ("child-space", child_space),
                    ("other", other),
                )
            }
            graph = Graph(checkout, packages, {"test_programs": []})
            reads = literal_reads(checkout, tree, graph)
            for expected in (
                "api/crates/other/src/a.rs",
                "api/crates/parent/child+v1/src/a+b.rs",
                "api/crates/parent/child one/src/c,d.rs",
                "api/crates/parent/child+v1/src/joined.rs",
                "api/crates/other/src/e.rs",
                "api/crates/parent/child one/src/rev# 1.rs",
                "api/crates/other/src/w.rs",
                "api/crates/other/src/a,b.rs",
                "api/crates/other/src/two words.rs",
                "api/crates/other/src/first.rs",
                "api/crates/other/src/second.rs",
                "api/crates/other/src/with space.rs",
                "api/crates/other/src/with,comma.rs",
                "api/crates/other/src/f.rs",
            ):
                self.assertIn(expected, reads)
            self.assertNotIn("api/crates", reads)
            self.assertNotIn("api/crates/other/src", reads)
            self.assertNotIn("api/crates/other/tests", reads)
            self.assertNotIn("api/crates/other/src/a", reads)
            self.assertNotIn("api/crates/other/src/two", reads)
            self.assertFalse(any("explanation" in path for path in reads))
            self.assertTrue(all(graph.owner(path) is not None for path in reads))

    def test_split_literal_paths_and_escapes(self):
        with TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            parent = root / "api/crates/parent"
            child = parent / "child"
            leaf = parent / "src/components/leaf"
            for path in (parent, child, leaf):
                (path / "src").mkdir(parents=True, exist_ok=True)
            source = parent / "src/lib.rs"
            source.write_text(
                'const ONE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"),\n'
                '    "/child", "/src/", "lib.rs"));\n'
                'const TWO: &str = include_str!("../child/src/l\\u{69}b2.rs");\n'
                'const THREE: &str = include_str!("../child/src/a\\x20b.rs");\n'
                'fn demo() { root.join("child").join("src").join("joined.rs"); }\n'
                'fn listing() { std::fs::read_dir("./src"); }\n')
            checkout = Checkout(root / ".agents/skills/verify")
            checkout.git("init", "-q")
            checkout.git("add", "--", "api/crates/parent/src/lib.rs")
            tree = checkout.git("write-tree").stdout.strip()
            packages = {path.name: {"manifest_path": str(path / "Cargo.toml"), "targets": [], "dependencies": []}
                        for path in (parent, child, leaf)}
            graph = Graph(checkout, packages, {"test_programs": []})
            for revision in (tree, None):
                reads = literal_reads(checkout, revision, graph)
                for filename in ("lib.rs", "lib2.rs", "a b.rs", "joined.rs"):
                    self.assertIn("api/crates/parent/child/src/" + filename, reads)
                self.assertIn("api/crates/parent/src/components/leaf", reads)
                self.assertNotIn("api/crates/parent/src", reads)
            source.write_text('const KEY: &str = include_str!(choose_path!());\n')
            self.assertEqual(literal_reads(checkout, None, graph), {"api/crates"})

    def test_ordinary_selection_uses_the_registered_owner_and_its_consumers(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            data = root / "api/formal"
            data.mkdir(parents=True)
            inputs = {"shared_paths": [], "test_programs": [], "image_packages": {}}
            (data / "product-inputs.json").write_text(json.dumps(inputs))
            checkout = SimpleNamespace(root=root, skill=root / ".agents/skills/verify", revision=lambda _: "head",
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
