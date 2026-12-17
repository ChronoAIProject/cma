"""Cargo 1.96 workspace discovery and merged workspace exclusion semantics."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, SECTIONS, World


class WorkspaceTests(Assertions):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="cmaeg-workspace-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def check(self, world):
        world.write(self.root)
        report = world.check()
        self.assertEqual(dag.check_repository(self.root), report)
        return report

    def cli(self):
        return subprocess.run([sys.executable, "-B", dag.__file__, str(self.root)],
                              text=True, capture_output=True, env={**os.environ, "PATH": ""})

    def cycle_world(self, helper="shared-helper", directory=None):
        world = World()
        world.local("cmaeg", '[dependencies]\ncma-service-auth = { path = "../cma-service-auth" }',
                    ["cma-service-auth"])
        world.local("cma-service-auth", '[dependencies]\n'
                    f'helper = {{ package = "{helper}", path = "../{directory or helper}" }}', [helper])
        back = "../" * ((directory or helper).count("/") + 1) + "cmaeg"
        world.local(helper, f'[dev-dependencies]\ncmaeg = {{ path = "{back}" }}',
                    ["cmaeg"], directory=directory)
        world.workspace["workspace"]["members"] = ["crates/cmaeg"]
        return world

    def assertCycle(self, report, cycle):
        self.assertEqual([(d.code, d.message) for d in report.diagnostics],
                         [("CYCLE", "dependency cycle: " + cycle)])

    def test_cycle_through_implicit_shared_helper(self):
        world = self.cycle_world()
        cycle = "cmaeg -> cma-service-auth -> shared-helper -> cmaeg"
        for excluded in ([], ["crates/shared-*"], ["crates/shared"]):
            with self.subTest(excluded=excluded):
                world.workspace["workspace"].update(
                    members=["crates/cmaeg", "crates/cma-service-auth"], exclude=excluded)
                self.assertCycle(self.check(world), cycle)
                result = self.cli()
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn(cycle, result.stderr)
        world.workspace["workspace"]["members"] = ["crates/*"]
        self.assertCycle(self.check(world), cycle)

    def test_multi_hop_implicit_cycle(self):
        world = World()
        for source, target in zip(("cmaeg", "a", "b", "c"), ("a", "b", "c", "cmaeg")):
            world.local(source, f'[dev-dependencies]\n{target} = {{ path = "../{target}" }}', [target])
        world.workspace["workspace"]["members"] = ["crates/cmaeg"]
        report = self.check(world)
        self.assertEqual({d.code for d in report.diagnostics}, {"TIER", "CYCLE"})
        self.assertIn("cmaeg -> a -> b -> c -> cmaeg", str(report.diagnostics))

    def test_implicit_members_in_every_dependency_section(self):
        for section in SECTIONS:
            for inherited in (False, True):
                with self.subTest(section=section, inherited=inherited):
                    world = self.cycle_world()
                    spec = '{ package = "shared-helper", path = "../shared-helper" }'
                    if inherited:
                        spec = "{ workspace = true }"
                        world.workspace["workspace"]["dependencies"] = {
                            "helper": {"package": "shared-helper", "path": "crates/shared-helper"}}
                    world.documents["crates/cma-service-auth/Cargo.toml"] = tomllib.loads(
                        '[package]\nname = "cma-service-auth"\nversion = "0.1.0"\n'
                        f'[{section}]\nhelper = {spec}')
                    self.assertCycle(self.check(world),
                                     "cmaeg -> cma-service-auth -> shared-helper -> cmaeg")

    def test_implicit_optional_member_is_discovered(self):
        world = self.cycle_world()
        world.documents["crates/cmaeg/Cargo.toml"]["dependencies"]["cma-service-auth"]["optional"] = True
        self.assertCycle(self.check(world), "cmaeg -> cma-service-auth -> shared-helper -> cmaeg")

    def test_implicit_cmaeg_member_is_checked(self):
        world = World()
        world.local("cmaeg", '[dependencies]\ncmaeg-core = { path = "../cmaeg-core" }', ["cmaeg-core"])
        world.local("cmaeg-core", '[dependencies]\naxum = "1"', ["axum"])
        world.package("axum")
        world.workspace["workspace"]["members"] = ["crates/cmaeg"]
        report = self.check(world)
        self.assertEqual(report.members, ("cmaeg", "cmaeg-core"))
        self.assertEqual([(d.code, d.root) for d in report.diagnostics], [("FORBIDDEN", "cmaeg-core")])

    def test_unused_workspace_paths_are_not_discovered(self):
        world = World()
        world.local("cmaeg")
        world.local("cmaeg-unknown")
        world.workspace["workspace"].update(members=["crates/cmaeg"], dependencies={
            "cmaeg-unknown": {"path": "crates/cmaeg-unknown"}, "missing": {"path": "crates/missing"}})
        report = self.check(world)
        self.assertTrue(report.ok, report.diagnostics)
        self.assertEqual(report.members, ("cmaeg",))

    def test_root_package_discovers_implicit_members(self):
        world = World()
        world.local("cma-service-auth", '[dev-dependencies]\ncmaeg = { path = "../.." }', ["cmaeg"])
        world.package("cmaeg", ["cma-service-auth"], version="0.1.0", source=None)
        world.workspace.update(package={"name": "cmaeg", "version": "0.1.0"},
                               dependencies={"cma-service-auth": {"path": "crates/cma-service-auth"}})
        world.workspace["workspace"]["members"] = []
        self.assertCycle(self.check(world), "cmaeg -> cma-service-auth -> cmaeg")

    def test_literal_exclusions_apply_to_glob_members(self):
        world = World()
        world.local("cmaeg-core")
        world.local("cmaeg-unknown", directory="excluded-dir/shared-helper")
        for excluded, included in (
            ("crates/excluded-dir", False), ("crates/excluded-dir/shared-helper", False),
            ("crates/excluded-*", True), ("crates/excluded-dir/shared-*", True), ("crates/excluded", True),
            (".", False), ("..", False), ("../excluded-dir", True),
            ("crates/excluded-dir/../excluded-dir", False),
        ):
            with self.subTest(excluded=excluded):
                world.workspace["workspace"].update(
                    exclude=[excluded], members=["crates/cmaeg-core", "crates/excluded-dir/*"])
                report = self.check(world)
                self.assertEqual("cmaeg-unknown" in report.members, included)
                self.assertEqual([d.code for d in report.diagnostics], ["UNREGISTERED"] if included else [])

    def test_explicit_members_override_literal_exclusions(self):
        world = World()
        world.local("cmaeg-core")
        world.local("cmaeg-unknown", directory="excluded-dir/shared-helper")
        explicit, glob = "crates/excluded-dir/shared-helper", "crates/excluded-dir/*"
        for excluded in ("crates/excluded-dir", explicit):
            for entries in ([explicit], [glob, explicit], [explicit, glob]):
                with self.subTest(excluded=excluded, entries=entries):
                    world.workspace["workspace"].update(
                        exclude=[excluded], members=["crates/cmaeg-core", *entries])
                    report = self.check(world)
                    self.assertEqual(report.members, ("cmaeg-core", "cmaeg-unknown"))
                    self.assertEqual([d.code for d in report.diagnostics], ["UNREGISTERED"])

    def assertExcluded(self, world, path):
        from check_cmaeg_dag_workspace import Workspace
        world.write(self.root)
        for api in (None, self.root / "api"):
            source = Workspace(world.workspace, world.documents if api is None else {}, api=api)
            self.assertNotIn(path, source.discover_members())
        for check in (world.check, lambda: dag.check_repository(self.root)):
            report = check()
            self.assertTrue(report.ok, report.diagnostics)
            self.assertEqual(report.members, ("cmaeg",))

    def test_literal_exclusions_apply_to_implicit_path_members(self):
        for directory, excluded in (("shared-helper", "shared-helper"),
                                     ("excluded-dir/shared-helper", "excluded-dir"),
                                     ("excluded-dir/shared-helper", "excluded-dir/shared-helper")):
            for nested in (False, True):
                with self.subTest(directory=directory, excluded=excluded, nested=nested):
                    world = self.cycle_world(directory=directory)
                    path = f"crates/{directory}/Cargo.toml"
                    if nested:
                        world.documents[path]["workspace"] = {}
                    world.workspace["workspace"]["exclude"] = [f"crates/{excluded}"]
                    self.assertExcluded(world, path)

    def test_nested_workspace_ancestor_does_not_hide_implicit_cycle(self):
        world = self.cycle_world(directory="nested/shared-helper")
        world.documents["crates/nested/Cargo.toml"] = {"workspace": {"members": ["shared-helper"]}}
        self.assertCycle(self.check(world), "cmaeg -> cma-service-auth -> shared-helper -> cmaeg")
        world.workspace["workspace"]["exclude"] = ["crates/nested"]
        self.assertExcluded(world, "crates/nested/shared-helper/Cargo.toml")

    def test_member_declaring_workspace_fails_closed(self):
        for name in ("shared-helper", "cmaeg-unknown"):
            for members in (["crates/cmaeg"], ["crates/*"], ["crates/cmaeg", "crates/shared-helper"]):
                with self.subTest(name=name, members=members):
                    world = self.cycle_world(helper=name, directory="shared-helper")
                    world.documents["crates/shared-helper/Cargo.toml"]["workspace"] = {}
                    world.workspace["workspace"]["members"] = members
                    world.write(self.root)
                    for check in (world.check, lambda: dag.check_repository(self.root)):
                        with self.assertRaisesRegex(ValueError, "multiple workspace roots: "):
                            check()
                    result = self.cli()
                    self.assertEqual(result.returncode, 2, result.stdout)
                    self.assertIn("multiple workspace roots", result.stderr)
                    self.assertNotIn("Traceback", result.stderr)

    def test_path_dependencies_outside_workspace_are_not_members(self):
        from check_cmaeg_dag_workspace import Workspace
        world = self.cycle_world()
        helper = world.documents.pop("crates/shared-helper/Cargo.toml")
        helper["dev-dependencies"]["cmaeg"]["path"] = "../../api/crates/cmaeg"
        world.documents["../api-sibling/shared-helper/Cargo.toml"] = helper
        world.write(self.root)
        (self.root / "api/crates/helper-link").symlink_to(
            self.root / "api-sibling/shared-helper", target_is_directory=True)
        for path in ("../../../api-sibling/shared-helper", "../helper-link"):
            with self.subTest(path=path):
                world.documents["crates/cma-service-auth/Cargo.toml"]["dependencies"]["helper"]["path"] = path
                world.write(self.root)
                source = Workspace(world.workspace, {}, api=self.root / "api")
                self.assertEqual(source.discover_members(),
                                 {"crates/cmaeg/Cargo.toml", "crates/cma-service-auth/Cargo.toml"})
                report = dag.check_repository(self.root)
                self.assertTrue(report.ok, report.diagnostics)
                self.assertEqual(report.members, ("cmaeg",))

    def test_shared_implicit_member_is_discovered_once(self):
        world = self.cycle_world()
        world.documents["crates/cmaeg/Cargo.toml"]["dev-dependencies"] = {
            "cma-service-auth": {"path": "../cma-service-auth/."}}
        self.assertCycle(self.check(world), "cmaeg -> cma-service-auth -> shared-helper -> cmaeg")

    def test_explicit_path_dependency_overrides_exclusion_and_keeps_its_edges(self):
        world = self.cycle_world()
        world.workspace["workspace"].update(
            members=["crates/cmaeg", "crates/shared-helper"], exclude=["crates/shared-helper"])
        self.assertCycle(self.check(world), "cmaeg -> cma-service-auth -> shared-helper -> cmaeg")
        world.documents["crates/shared-helper/Cargo.toml"]["workspace"] = {}
        world.write(self.root)
        for check in (world.check, lambda: dag.check_repository(self.root)):
            with self.assertRaisesRegex(ValueError, "multiple workspace roots: "):
                check()

    def test_internal_symlink_dependencies_use_the_same_member_identity(self):
        world = self.cycle_world()
        world.write(self.root)
        (self.root / "api/crates/helper-link").symlink_to("shared-helper", target_is_directory=True)
        world.documents["crates/cma-service-auth/Cargo.toml"]["dependencies"]["helper"]["path"] = "../helper-link"
        world.write(self.root)
        self.assertCycle(dag.check_repository(self.root),
                         "cmaeg -> cma-service-auth -> shared-helper -> cmaeg")

    def test_every_implicit_leaf_keeps_tiers_purity_and_closure(self):
        for leaf in sorted(dag.LEAVES):
            with self.subTest(leaf=leaf):
                world = World()
                world.local("cmaeg", f'[dependencies]\n{leaf} = {{ path = "../{leaf}" }}', [leaf])
                world.local(leaf, '[features]\nextra = ["domain/openapi"]\n[dependencies]\n'
                            'domain = { package = "cmaeg-core", path = "../cmaeg-core", default-features = false }',
                            ["cmaeg-core"])
                world.core()
                world.workspace["workspace"]["members"] = ["crates/cmaeg"]
                report = self.check(world)
                self.assertEqual(report.checked_leaves, (leaf,))
                self.assertEqual({(d.code, d.root) for d in report.diagnostics}, {("LEAF_PURITY", leaf)})
                self.assertIn("meteroid-utoipa", str(report.diagnostics))
                document = world.documents[f"crates/{leaf}/Cargo.toml"]
                document["dependencies"]["upward"] = {"package": "cmaeg", "path": "../cmaeg"}
                world.lock["package"][1]["dependencies"].append("cmaeg")
                self.assertIn("TIER", {d.code for d in self.check(world).diagnostics})

    def test_implicit_storage_keeps_mongodb_and_technical_library_allowances(self):
        world = World()
        world.local("cmaeg", '[dependencies]\ncmaeg-storage = { path = "../cmaeg-storage" }', ["cmaeg-storage"])
        dependencies = ["cmaeg-core", "cma-service-migrations", "cma-resource-execution-protocol"]
        world.local("cmaeg-storage", '[dependencies]\nmongodb = "1"\n' + "\n".join(
            f'{name} = {{ path = "../{name}" }}' for name in dependencies), ["mongodb", *dependencies])
        world.package("mongodb")
        for name in dependencies:
            world.local(name)
        world.workspace["workspace"]["members"] = ["crates/cmaeg"]
        report = self.check(world)
        self.assertTrue(report.ok, report.diagnostics)
        self.assertEqual(report.checked_leaves, ("cmaeg-storage",))

    def test_excluded_helper_cannot_hide_a_leaf_dependency_closure(self):
        world = World()
        world.local("cmaeg-storage", '[dependencies]\n'
                    'cma-service-migrations = { path = "../cma-service-migrations" }',
                    ["cma-service-migrations"])
        world.local("cma-service-migrations", '[dependencies]\n'
                    'helper = { path = "../helper" }', ["helper"])
        world.local("helper", '[dependencies]\nreqwest = "1"', ["reqwest"])
        world.package("reqwest")
        world.workspace["workspace"].update(members=["crates/cmaeg-storage"], exclude=["crates/helper"])
        world.write(self.root)
        for check in (world.check, lambda: dag.check_repository(self.root)):
            with self.assertRaisesRegex(dag.InputError, "missing local manifest: helper"):
                check()

    def test_glob_member_patterns_match_filesystem_and_bundle(self):
        world = World()
        world.local("cmaeg-core")
        world.local("cmaeg-unknown", directory="nested/cmaeg-unknown")
        for pattern, members in (
            ("crates/cmaeg-*", ("cmaeg-core",)),
            ("crates/cmaeg-cor?", ("cmaeg-core",)),
            ("crates/cmaeg-[cd]*", ("cmaeg-core",)),
            ("crates/**/cmaeg-*", ("cmaeg-core", "cmaeg-unknown")),
        ):
            with self.subTest(pattern=pattern):
                world.workspace["workspace"]["members"] = [pattern]
                self.assertEqual(self.check(world).members, members)
