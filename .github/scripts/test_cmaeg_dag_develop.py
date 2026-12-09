"""Preserve merged DAG v1 behavior while introducing the v2 leaf purity policy."""

from pathlib import Path
import tempfile

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, SECTIONS, World


class DevelopTests(Assertions):
    def legacy_core(self):
        world = World()
        world.core('[dependencies]\nutoipa = { workspace = true }')
        world.package("meteroid-utoipa-gen")
        world.lock["package"][0]["dependencies"] = ["meteroid-utoipa-gen"]
        return world

    def test_real_repository(self):
        report = dag.check_repository(dag.REPO)
        self.assertTrue(report.ok, report.diagnostics)
        self.assertTrue({"cmaeg", "cmaeg-core", "cmaeg-engine", "cmaeg-execution",
                         "cmaeg-http"} <= set(report.members))
        self.assertEqual(set(report.checked_leaves) | set(report.missing_leaves), dag.LEAVES)

    def test_existing_schema_workspace_package_remains_allowed(self):
        world = self.legacy_core()
        world.local("cmaeg-engine", '[dependencies]\nutoipa = { workspace = true }\n'
                    'cmaeg-core = { path = "../cmaeg-core" }', ["meteroid-utoipa", "cmaeg-core"])
        for name in ("cmaeg", "cmaeg-execution", "cmaeg-http"):
            world.local(name, '[dependencies]\ncmaeg-engine = { path = "../cmaeg-engine" }',
                        ["cmaeg-engine"])
        report = self.assertPass(world)
        self.assertEqual(len(report.members), 5)
        self.assertEqual(report.checked_leaves, ())
        self.assertEqual(set(report.missing_leaves), dag.LEAVES)
        with tempfile.TemporaryDirectory(prefix="cmaeg-develop-") as temporary:
            root = Path(temporary)
            world.write(root)
            self.assertEqual(dag.check_repository(root), report)

    def test_engine_utoipa_policy_is_unchanged_without_feature_gates(self):
        for section in SECTIONS:
            for dependency in ("utoipa", "utoipa-axum", "utoipa-swagger-ui", "meteroid-utoipa"):
                with self.subTest(section=section, dependency=dependency):
                    world = World()
                    world.local("cmaeg-engine", f'[{section}]\nschema = '
                                f'{{ package = "{dependency}", version = "1" }}', [dependency])
                    world.package(dependency)
                    self.assertPass(world)

    def test_legacy_core_retains_every_declared_schema_prefix_ban(self):
        for section in SECTIONS:
            for dependency in ("utoipa", "UTOIPA_AXUM", "utoipagen", "utoipa-future-addon",
                               "meteroid-utoipa-gen", "METEROID_UTOIPA_AXUM"):
                for inherited in (False, True):
                    with self.subTest(section=section, dependency=dependency, inherited=inherited):
                        world = World()
                        spec = f'package = "{dependency}", version = "1"'
                        if inherited:
                            world.workspace["workspace"]["dependencies"] = {
                                "schema": {"package": dependency, "version": "1"}}
                            spec = "workspace = true"
                        world.local("cmaeg-core", f'[{section}]\nschema = {{ {spec} }}', [dependency])
                        world.package(dependency)
                        self.assertCode(world, "FORBIDDEN", dag.canonical_name(dependency))

    def test_schema_compatibility_does_not_hide_other_paths_to_the_same_package(self):
        world = self.legacy_core()
        document = world.documents["crates/cmaeg-core/Cargo.toml"]
        document["dependencies"]["bridge"] = "1"
        world.lock["package"][1]["dependencies"].append("bridge")
        world.package("bridge", ["meteroid-utoipa"])
        report = self.assertCode(world, "SCHEMA_DEFAULT", "bridge")
        self.assertTrue(any("bridge" in str(d.path) for d in report.diagnostics))

    def test_featureless_core_cannot_hide_indirect_schema_behind_a_helper(self):
        world = World()
        world.local("cmaeg-core", '[dependencies]\nbridge = "1"', ["bridge"])
        world.package("bridge", ["meteroid-utoipa"])
        world.package("meteroid-utoipa")
        self.assertCode(world, "SCHEMA_DEFAULT", "potential locked path")

    def test_schema_compatibility_ends_when_features_or_optional_schema_are_declared(self):
        for features, optional in (({"openapi": []}, False), ({"default": []}, False), ({}, True)):
            with self.subTest(features=features, optional=optional):
                world = self.legacy_core()
                document = world.documents["crates/cmaeg-core/Cargo.toml"]
                document["features"] = features
                document["dependencies"]["utoipa"]["optional"] = optional
                self.assertCode(world, "SCHEMA_DECLARATION")

    def test_each_future_leaf_rejects_schema_through_the_legacy_core(self):
        for leaf in sorted(dag.LEAVES):
            with self.subTest(leaf=leaf):
                world = self.legacy_core()
                world.local(leaf, '[dependencies]\n'
                            'cmaeg-core = { path = "../cmaeg-core", default-features = false }',
                            ["cmaeg-core"])
                report = self.assertCode(world, "LEAF_PURITY", "meteroid-utoipa")
                self.assertEqual(report.checked_leaves, (leaf,))
                self.assertEqual({d.root for d in report.diagnostics}, {leaf})
                self.assertTrue(all(len(d.path) >= 3 for d in report.diagnostics))

    def test_each_future_leaf_is_checked_as_soon_as_it_lands(self):
        for leaf in sorted(dag.LEAVES):
            with self.subTest(leaf=leaf):
                world = World()
                world.local(leaf, '[dependencies]\nserde_json = "1"', ["serde_json"])
                world.package("serde_json")
                for name in ("cmaeg", "cmaeg-core", "cmaeg-engine", "cmaeg-execution", "cmaeg-http"):
                    world.local(name)
                report = self.assertPass(world)
                self.assertEqual(report.checked_leaves, (leaf,))
                self.assertEqual(len(report.missing_leaves), 9)
                world.lock["package"][0]["dependencies"].append("reqwest")
                world.documents[f"crates/{leaf}/Cargo.toml"]["dev-dependencies"] = {"reqwest": "1"}
                world.package("reqwest")
                self.assertCode(world, "LEAF_PURITY", "reqwest")

    def test_inherited_dependency_names_are_normalized(self):
        for source, alias, inherited_alias, dependency in (
            ("CMAEG_Core", "WEB", "web", "AXUM"),
            ("CMAEG_Core", "DATABASE", "database", "MONGODB"),
            ("CMAEG_Core", "SCHEMA_UI", "schema-ui", "UTOIPA_SWAGGER_UI"),
            ("CMAEG_Storage", "CLIENT", "client", "REQWEST"),
            ("CMAEG_Storage", "SCHEMA", "schema", "UTOIPA_AXUM"),
            ("CMAEG_Engine", "TOKIO_TUNGSTENITE", "tokio-tungstenite", "tokio-tungstenite"),
            ("CMAEG_Console", "METEROID_UTOIPA", "meteroid-utoipa", "meteroid-utoipa"),
            ("CMAEG_Console", "UTOIPA_AXUM", "utoipa-axum", "METEROID_UTOIPA_AXUM"),
        ):
            with self.subTest(source=source, alias=alias):
                world = World()
                world.local(source, f'[dependencies]\n{alias} = {{ workspace = true }}', [dependency])
                world.workspace["workspace"]["dependencies"] = {
                    inherited_alias: {"package": dependency, "version": "1"}}
                world.package(dependency)
                report = world.check()
                self.assertFalse(report.ok)
                self.assertIn(dag.canonical_name(dependency), str(report.diagnostics))

    def test_inherited_paths_resolve_relative_to_workspace_with_normalized_aliases(self):
        world = World()
        world.local("cmaeg-core", '[features]\ntest-support = []')
        world.local("cmaeg-engine", '[dependencies]\nPROTOCOL_HELPER = '
                    '{ workspace = true, features = ["test-support"] }', ["cmaeg-core"])
        world.workspace["workspace"]["dependencies"] = {
            "protocol-helper": {"package": "cmaeg-core", "path": "crates/cmaeg-core"}}
        world.workspace["workspace"]["members"] = ["crates/cmaeg-engine"]
        self.assertPass(world, ["cmaeg-core", "cmaeg-engine"])

    def test_third_party_bans_use_package_name_not_alias(self):
        for source in ("cmaeg-core", "cmaeg-storage"):
            for alias in ("axum", "mongodb", "reqwest", "utoipa", "utoipa-swagger-ui"):
                for inherited in (False, True):
                    with self.subTest(source=source, alias=alias, inherited=inherited):
                        world = World()
                        spec = 'package = "serde", version = "1"'
                        if inherited:
                            world.workspace["workspace"]["dependencies"] = {
                                alias: {"package": "serde", "version": "1"}}
                            spec = "workspace = true"
                        world.local(source, f'[dependencies]\n{alias} = {{ {spec} }}', ["serde"])
                        world.package("serde")
                        self.assertPass(world)

    def test_core_and_storage_allowed_dependencies_in_every_section(self):
        for source, dependencies in {
            "cmaeg-core": ("serde", "serde_json", "mockall", "not-utoipa", "axum-extra", "reqwest-middleware"),
            "cmaeg-storage": ("mongodb", "serde", "mockall", "not-utoipa", "axum-extra", "reqwest-middleware"),
        }.items():
            for dependency in dependencies:
                for section in SECTIONS:
                    for inherited in (False, True):
                        with self.subTest(source=source, dependency=dependency, section=section, inherited=inherited):
                            world = World()
                            spec = f'package = "{dependency}", version = "1"'
                            if inherited:
                                world.workspace["workspace"]["dependencies"] = {
                                    "helper": {"package": dependency, "version": "1"}}
                                spec = "workspace = true"
                            world.local(source, f'[{section}]\nhelper = {{ {spec} }}', [dependency])
                            world.package(dependency)
                            self.assertPass(world)

    def test_unregistered_implicit_path_member_fails_closed(self):
        world = World()
        world.local("cmaeg-core")
        world.local("cmaeg-unknown")
        world.local("cma", '[dev-dependencies]\ncmaeg-unknown = { path = "../cmaeg-unknown" }',
                    ["cmaeg-unknown"])
        world.workspace["workspace"]["members"] = ["crates/cmaeg-core", "crates/cma"]
        self.assertCode(world, "MEMBERSHIP", "cmaeg-unknown")
        self.assertCode(world, "UNREGISTERED", "cmaeg-unknown")

    def test_root_package_is_a_workspace_member(self):
        world = World()
        world.workspace["package"] = {"name": "cmaeg-unknown", "version": "0.1.0"}
        world.package("cmaeg-unknown", version="0.1.0", source=None)
        self.assertCode(world, "UNREGISTERED", "cmaeg-unknown")
