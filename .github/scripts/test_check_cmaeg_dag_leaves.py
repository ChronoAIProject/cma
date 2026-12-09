"""Synthetic purity, closure, and CLI coverage for all ten strict leaves."""

import itertools
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, SECTIONS, World


STRICT_LEAVES = (
    "cmaeg-console",
    "cmaeg-delivery",
    "cmaeg-discord",
    "cmaeg-github",
    "cmaeg-lark",
    "cmaeg-media",
    "cmaeg-storage",
    "cmaeg-telegram",
    "cmaeg-tools",
    "cmaeg-whatsapp",
)
NEW_LEAVES = ("cmaeg-telegram", "cmaeg-github")
FORBIDDEN = (
    "utoipa",
    "utoipa-gen",
    "utoipaFuture",
    "meteroid-utoipa",
    "meteroid-utoipa-gen",
    "meteroid-utoipaFuture",
    "axum",
    "reqwest",
    "hyper",
    "tower-http",
    "mongodb",
    "cma-service-auth",
    "tokio-tungstenite",
    "METERoid_UTOIPA",
    "TOKIO_TUNGSTENITE",
)


class StrictLeafTests(Assertions):
    def test_new_leaves_accept_pure_external_dependencies(self):
        for leaf in NEW_LEAVES:
            with self.subTest(leaf=leaf):
                world = World()
                world.local(
                    leaf,
                    '[dependencies]\nserde_json = "1"',
                    ["serde_json"],
                )
                world.package("serde_json", ["serde"])
                world.package("serde")
                report = self.assertPass(world, [leaf])
                self.assertEqual(report.checked_leaves, (leaf,))

    def test_leaf_workspace_allowlists_include_storage_technical_dependencies(self):
        for leaf in STRICT_LEAVES:
            with self.subTest(leaf=leaf):
                expected = {"cmaeg-core"}
                if leaf == "cmaeg-storage":
                    expected.update(("cma-service-migrations", "cma-resource-execution-protocol"))
                self.assertEqual(dag.ALLOW[leaf], expected)

    def test_new_leaves_accept_pure_core_even_when_optional(self):
        for leaf, optional in itertools.product(NEW_LEAVES, (False, True)):
            with self.subTest(leaf=leaf, optional=optional):
                world = World()
                world.core()
                world.local(
                    leaf,
                    '[dependencies]\ncore = { package = "cmaeg-core", '
                    'path = "../cmaeg-core", default-features = false, '
                    f'optional = {str(optional).lower()} }}',
                    ["cmaeg-core"],
                )
                self.assertPass(world)

    def test_every_leaf_enforces_dependency_bans_and_storage_exception_in_every_section(self):
        for leaf, dependency, section in itertools.product(
            STRICT_LEAVES, FORBIDDEN, SECTIONS
        ):
            with self.subTest(leaf=leaf, dependency=dependency, section=section):
                world = World()
                world.local(
                    leaf,
                    f'[{section}]\ninnocent = {{ package = "{dependency}", '
                    'version = "1", default-features = false }',
                    [dependency],
                )
                world.package(dependency)
                if (leaf, dependency) == ("cmaeg-storage", "mongodb"):
                    self.assertPass(world)
                else:
                    self.assertCode(world, "LEAF_PURITY", dag.canonical_name(dependency))

    def test_new_leaves_reject_hidden_optional_and_inherited_dependencies(self):
        for leaf, dependency, feature in itertools.product(
            NEW_LEAVES, FORBIDDEN, ("", '[features]\nextra = ["dep:hidden"]\n')
        ):
            with self.subTest(leaf=leaf, dependency=dependency, feature=feature):
                world = World()
                world.workspace["workspace"]["dependencies"] = {
                    "hidden": {"package": dependency, "version": "1"}
                }
                world.local(
                    leaf,
                    feature + '[dependencies]\nhidden = { workspace = true, '
                    'optional = true, default-features = false }',
                    [dependency],
                )
                world.package(dependency)
                self.assertCode(world, "LEAF_PURITY", dag.canonical_name(dependency))

    def test_every_leaf_enforces_external_closure_bans_and_storage_exception(self):
        for leaf, dependency in itertools.product(STRICT_LEAVES, FORBIDDEN):
            with self.subTest(leaf=leaf, dependency=dependency):
                world = World()
                world.local(
                    leaf,
                    '[dependencies]\nbridge = { version = "1", '
                    'default-features = false }',
                    ["bridge"],
                )
                world.package("bridge", [dependency])
                world.package(dependency)
                if (leaf, dependency) == ("cmaeg-storage", "mongodb"):
                    self.assertPass(world)
                    continue
                report = self.assertCode(world, "LEAF_PURITY")
                diagnostic, = report.diagnostics
                self.assertEqual(diagnostic.root, leaf)
                self.assertEqual(len(diagnostic.path), 3)
                self.assertIn(dag.canonical_name(dependency), diagnostic.path[-1])
                self.assertIn("potential locked path", diagnostic.message)

    def test_storage_mongodb_exception_keeps_transitive_bans(self):
        for dependency in FORBIDDEN:
            if dependency == "mongodb":
                continue
            with self.subTest(dependency=dependency):
                world = World()
                world.local("cmaeg-storage",
                            '[dependencies]\nmongodb = "1"', ["mongodb"])
                world.package("mongodb", [dependency])
                world.package(dependency)
                report = self.assertCode(world, "LEAF_PURITY")
                diagnostic, = report.diagnostics
                self.assertEqual(diagnostic.root, "cmaeg-storage")
                self.assertEqual(len(diagnostic.path), 3)
                self.assertIn(dag.canonical_name(dependency), diagnostic.path[-1])

    def test_every_leaf_rejects_sibling_crates_in_every_section(self):
        for leaf, sibling, section in itertools.product(
            STRICT_LEAVES, sorted(dag.ALLOW), SECTIONS
        ):
            if sibling in (leaf, "cmaeg-core"):
                continue
            with self.subTest(leaf=leaf, sibling=sibling, section=section):
                world = World()
                world.local(sibling)
                world.local(
                    leaf,
                    f'[{section}]\ncore = {{ package = "{sibling}", '
                    f'path = "../{sibling}" }}',
                    [sibling],
                )
                report = self.assertCode(world, "TIER", sibling)
                self.assertTrue(any(
                    d.code == "LEAF_PURITY" and d.root == leaf
                    and sibling in d.path[-1]
                    for d in report.diagnostics
                ))

    def test_new_leaves_reject_optional_sibling_dependencies(self):
        for leaf in NEW_LEAVES:
            with self.subTest(leaf=leaf):
                sibling = next(name for name in NEW_LEAVES if name != leaf)
                world = World()
                world.local(sibling)
                world.local(
                    leaf,
                    '[dependencies]\nplugin = { '
                    f'package = "{sibling}", path = "../{sibling}", '
                    'optional = true, default-features = false }',
                    [sibling],
                )
                self.assertCode(world, "TIER", sibling)
                self.assertCode(world, "LEAF_PURITY", sibling)

    def test_every_leaf_rejects_cmaeg_siblings_hidden_in_external_lock_edges(self):
        for leaf, sibling in itertools.product(
            STRICT_LEAVES, ("cmaeg-engine", "CMAEG_Unknown", "cmaeg")
        ):
            with self.subTest(leaf=leaf, sibling=sibling):
                world = World()
                world.local(leaf, '[dependencies]\nbridge = "1"', ["bridge"])
                world.package("bridge", [sibling])
                world.package(sibling)
                report = self.assertCode(world, "LEAF_PURITY")
                diagnostic, = report.diagnostics
                self.assertEqual(diagnostic.root, leaf)
                self.assertEqual(len(diagnostic.path), 3)
                self.assertIn(dag.canonical_name(sibling), diagnostic.path[-1])
                self.assertIn("potential locked path", diagnostic.message)

    def test_new_leaves_cannot_enable_core_openapi(self):
        for leaf in NEW_LEAVES:
            with self.subTest(leaf=leaf):
                world = World()
                world.core()
                world.local(
                    leaf,
                    '[features]\nexport = ["core/openapi"]\n'
                    '[dependencies]\ncore = { package = "cmaeg-core", '
                    'path = "../cmaeg-core", optional = true, '
                    'default-features = false }',
                    ["cmaeg-core"],
                )
                report = self.assertCode(world, "LEAF_PURITY", "meteroid-utoipa")
                diagnostic, = report.diagnostics
                self.assertEqual(diagnostic.root, leaf)
                self.assertEqual(len(diagnostic.path), 3)

    def test_each_missing_leaf_is_reported_and_required_only_on_request(self):
        for missing in STRICT_LEAVES:
            with self.subTest(missing=missing):
                world = World()
                present = tuple(leaf for leaf in STRICT_LEAVES if leaf != missing)
                for leaf in present:
                    world.local(leaf)
                report = self.assertPass(world)
                self.assertEqual(report.checked_leaves, present)
                self.assertEqual(report.missing_leaves, (missing,))
                report = world.check(require_all_leaves=True)
                self.assertFalse(report.ok)
                self.assertEqual(report.diagnostics, [
                    dag.Diagnostic("MISSING_LEAVES", "workspace", missing)
                ])


class StrictLeafCliTests(unittest.TestCase):
    def test_all_leaves_and_each_new_leaf_missing_through_real_cli(self):
        for missing, as_json in itertools.product((None, *NEW_LEAVES), (False, True)):
            with self.subTest(missing=missing, as_json=as_json):
                with tempfile.TemporaryDirectory(prefix="cmaeg-ten-leaves-") as temp:
                    root = Path(temp)
                    api = root / "api"
                    present = [leaf for leaf in STRICT_LEAVES if leaf != missing]
                    lock = "version = 4\n"
                    for leaf in present:
                        manifest = api / "crates" / leaf / "Cargo.toml"
                        manifest.parent.mkdir(parents=True)
                        package = f'name = "{leaf}"\nversion = "0.1.0"\n'
                        manifest.write_text("[package]\n" + package)
                        lock += "[[package]]\n" + package
                    members = json.dumps([f"crates/{leaf}" for leaf in present])
                    (api / "Cargo.toml").write_text(f"[workspace]\nmembers = {members}\n")
                    (api / "Cargo.lock").write_text(lock)
                    command = [
                        sys.executable, "-B", str(Path(dag.__file__).resolve()),
                        str(root), "--require-all-leaves",
                    ]
                    if as_json:
                        command.append("--json")
                    result = subprocess.run(
                        command, text=True, capture_output=True, check=False,
                        env={**os.environ, "PATH": ""},
                    )
                self.assertEqual(result.returncode, int(missing is not None), result.stderr)
                if as_json:
                    report = json.loads(result.stdout)
                    self.assertEqual(report["status"], "violation" if missing else "pass")
                    self.assertEqual(report["checked_leaves"], present)
                    self.assertEqual(report["missing_leaves"], [missing] if missing else [])
                    self.assertEqual(report["diagnostics"], [{
                        "code": "MISSING_LEAVES", "root": "workspace",
                        "message": missing, "path": [], "evidence": [],
                    }] if missing else [])
                    self.assertEqual(result.stderr, "")
                else:
                    self.assertIn(f"{len(present)}/10 strict leaves", result.stdout)
                    if missing:
                        self.assertIn(f"Absent leaves: {missing}", result.stdout)
                        self.assertIn("MISSING_LEAVES: workspace: " + missing, result.stderr)
                    else:
                        self.assertNotIn("Absent leaves", result.stdout)
                        self.assertEqual(result.stderr, "")
