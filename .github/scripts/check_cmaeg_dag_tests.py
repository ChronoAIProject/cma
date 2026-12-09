#!/usr/bin/env python3
"""Synthetic tier and package-name regressions; direct execution runs the full suite."""

from pathlib import Path
import unittest

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, SECTIONS, World


class DagTests(Assertions):
    def test_valid_full_graph(self):
        edges = {
            "cmaeg-core": [],
            "cma-service-auth": [],
            "cma-service-migrations": [],
            "cma-resource-execution-protocol": [],
            "cma-effective-config": [],
            "cma-runtime-policy": [],
            "cma-allocator-qualification": [],
            "cmaeg-engine": ["cmaeg-core", "cma-resource-execution-protocol"],
            "cmaeg-storage": ["cmaeg-core", "cma-service-migrations",
                              "cma-resource-execution-protocol"],
            "cmaeg-media": ["cmaeg-core"],
            "cmaeg-providers": ["cmaeg-storage"],
            "cmaeg-console": ["cmaeg-core"],
            "cmaeg-github": ["cmaeg-core"],
            "cmaeg-discord": ["cmaeg-core"],
            "cmaeg-whatsapp": ["cmaeg-core"],
            "cmaeg-lark": ["cmaeg-core"],
            "cmaeg-telegram": ["cmaeg-core"],
            "cmaeg-delivery": ["cmaeg-core"],
            "cmaeg-tools": ["cmaeg-core"],
            "cmaeg-execution": ["cmaeg-delivery", "cmaeg-providers", "cmaeg-media"],
            "cmaeg-ingress": ["cmaeg-execution", "cmaeg-github", "cmaeg-discord"],
            "cmaeg-http": ["cmaeg-ingress", "cmaeg-tools", "cmaeg-console"],
        }
        edges["cmaeg"] = list(edges)
        world = World()
        for name, dependencies in edges.items():
            body = "[dependencies]\n" + "\n".join(
                f'"{dependency}" = {{ path = "../{dependency}" }}' for dependency in dependencies
            )
            world.local(name, body, dependencies)
        report = self.assertPass(world, members=[name for name in edges if dag.is_cmaeg(name)])
        self.assertEqual(len(report.checked_leaves), 10)

    def edge(self, source, target, section="dependencies", spec=None):
        world = World()
        world.local(target, '[features]\ntest-support = []')
        spec = spec or f'{{ path = "../{target}" }}'
        world.local(source, f'[{section}]\n"{target}" = {spec}', [target])
        return world

    def test_downward_test_support_and_upward_edges_in_every_section(self):
        for section in SECTIONS:
            with self.subTest(section=section):
                world = self.edge("cmaeg-execution", "cmaeg-engine", section,
                                  '{ path = "../cmaeg-engine", features = ["test-support"] }')
                self.assertPass(world)
                world = self.edge("cmaeg-engine", "cmaeg-execution", section)
                report = self.assertCode(world, "TIER", section.replace("'", ""))
                self.assertIn(("cmaeg-engine", "cmaeg-execution"),
                              [d.path for d in report.diagnostics])

    def test_core_rejects_every_workspace_dependency(self):
        for target in ("cmaeg-engine", "cma-service-auth", "synthetic-library"):
            with self.subTest(target=target):
                self.assertCode(self.edge("cmaeg-core", target), "TIER")

    def test_cross_platform_horizontal_edges_rejected(self):
        platforms = ("cmaeg-discord", "cmaeg-whatsapp", "cmaeg-lark", "cmaeg-telegram")
        for source in platforms:
            for target in platforms:
                if source != target:
                    with self.subTest(source=source, target=target):
                        self.assertCode(self.edge(source, target), "TIER")

    def test_tier_boundaries_and_shared_library_allowlists(self):
        boundaries = {
            "cmaeg-engine": ["cma-service-auth", "cma-service-migrations"],
            "cmaeg-storage": ["cma-service-auth", "cmaeg-media", "cmaeg-http", "cma-effective-config"],
            "cmaeg-media": ["cmaeg-discord"],
            "cmaeg-providers": ["cmaeg-media"],
            "cmaeg-console": ["cmaeg-github"],
            "cmaeg-github": ["cmaeg-media"],
            "cmaeg-discord": ["cmaeg-providers"],
            "cmaeg-delivery": ["cmaeg-providers", "cmaeg-tools", "cmaeg-execution"],
            "cmaeg-tools": ["cmaeg-execution", "cmaeg-ingress", "cmaeg-http", "cmaeg-console"],
            "cmaeg-execution": ["cmaeg-tools", "cmaeg-ingress", "cmaeg-http", "cmaeg-console",
                                "cmaeg-discord", "cmaeg-github"],
            "cmaeg-ingress": ["cmaeg-tools", "cmaeg-http", "cmaeg-console", "cmaeg"],
            "cmaeg-http": ["cmaeg", "cma-effective-config"],
            "cmaeg": ["synthetic-library", "cma", "layer1-public", "layer2-core",
                      "layer3-adapter", "layer4-runtime"],
        }
        for source, targets in boundaries.items():
            for target in targets:
                with self.subTest(source=source, target=target):
                    self.assertCode(self.edge(source, target), "TIER")

    def test_third_party_bans_in_every_section(self):
        bans = {
            "cmaeg-core": ["axum", "mongodb", "reqwest", "utoipa", "meteroid-utoipa",
                           "utoipa-future-addon", "utoipagen", "meteroid-utoipa-gen"],
            "cmaeg-engine": ["mongodb", "axum", "reqwest", "tokio-tungstenite", "seccompiler",
                             "utoipa", "meteroid-utoipa", "utoipa-axum", "utoipa-swagger-ui"],
            "cmaeg-storage": ["axum", "reqwest", "utoipa", "meteroid-utoipa", "hyper", "cma-service-auth"],
            "cmaeg-github": ["axum"],
            "cmaeg-execution": ["axum"],
            "cmaeg-console": ["axum", "utoipa", "meteroid-utoipa", "utoipa-axum", "meteroid-utoipa-axum"],
        }
        for source, targets in bans.items():
            for target in targets:
                for section in SECTIONS:
                    for alias in (target, "renamed"):
                        for inherited in (False, True):
                            with self.subTest(source=source, target=target, section=section,
                                              alias=alias, inherited=inherited):
                                world = World()
                                spec = {"package": target, "version": "1"}
                                document = world.local(source, f'[{section}.{alias}]\nworkspace = true', [target])
                                if source in dag.GATED:
                                    document["features"] = {"openapi": []}
                                if inherited:
                                    world.workspace["workspace"]["dependencies"] = {alias: spec}
                                else:
                                    table = document
                                    if section.startswith("target."):
                                        table = next(iter(document["target"].values()))
                                    table[section.rsplit(".", 1)[-1]][alias] = spec
                                world.package(target)
                                code = ("SCHEMA_DECLARATION" if source in dag.GATED and target.startswith(dag.SCHEMA_PREFIXES)
                                        else "LEAF_PURITY" if source in dag.LEAVES else "FORBIDDEN")
                                self.assertCode(world, code, section.replace("'", ""))

    def test_package_identity_normalizes_case_and_underscores(self):
        for source, target in (("CMAEG_Core", "AXUM"), ("CMAEG_Core", "MONGODB"),
                               ("CMAEG_Core", "METEROID_UTOIPA"),
                               ("CMAEG_Storage", "REQWEST"), ("CMAEG_Storage", "UTOIPA_AXUM"),
                               ("CMAEG_Engine", "TOKIO_TUNGSTENITE"),
                               ("CMAEG_Console", "METEROID_UTOIPA_AXUM")):
            for inherited in (False, True):
                with self.subTest(source=source, target=target, inherited=inherited):
                    world = World()
                    spec = {"package": target, "version": "1"}
                    document = world.local(source, '[dependencies]\nEXACT_alias = { workspace = true }', [target])
                    if dag.canonical_name(source) in dag.GATED:
                        document["features"] = {"openapi": []}
                    if inherited:
                        world.workspace["workspace"]["dependencies"] = {"EXACT_alias": spec}
                    else:
                        document["dependencies"]["EXACT_alias"] = spec
                    world.package(target)
                    report = world.check()
                    self.assertFalse(report.ok)
                    self.assertIn(dag.canonical_name(source), report.members)
                    self.assertIn(dag.canonical_name(target), str(report.diagnostics))

    def test_allowed_names_and_banned_aliases_use_actual_package(self):
        for source in ("cmaeg-core", "cmaeg-storage"):
            for section in SECTIONS:
                for target in ("serde", "not-utoipa", "axum-extra", "reqwest-middleware"):
                    for inherited in (False, True):
                        with self.subTest(source=source, section=section, target=target, inherited=inherited):
                            world = World()
                            if inherited:
                                spec = 'workspace = true'
                                world.workspace["workspace"]["dependencies"] = {
                                    "utoipa": {"package": target, "version": "1"}}
                            else:
                                spec = f'package = "{target}", version = "1"'
                            world.local(source, f'[{section}]\nutoipa = {{ {spec} }}', [target])
                            world.package(target)
                            self.assertPass(world)

    def test_allowed_external_packages_and_unused_workspace_declarations(self):
        world = World()
        for source, target in (("cmaeg-engine", "serde"), ("cmaeg-storage", "mongodb"),
                               ("cmaeg-http", "axum")):
            world.local(source, f'[dependencies]\n{target} = "1"', [target])
            world.package(target)
        world.workspace["workspace"]["dependencies"] = {
            "schema": {"package": "meteroid-utoipa", "version": "1"}, "reqwest": "1"}
        self.assertPass(world)

    def test_optional_forbidden_subtables(self):
        for source, target in (("cmaeg-core", "axum"), ("cmaeg-engine", "mongodb"),
                               ("cmaeg-storage", "meteroid-utoipa")):
            world = World()
            world.local(source, f'[dependencies.renamed]\npackage = "{target}"\nversion = "1"\noptional = true', [target])
            world.package(target)
            self.assertCode(world, "LEAF_PURITY" if source in dag.LEAVES else "FORBIDDEN", "alias=renamed")

    def test_renamed_reverse_subtable_and_normalized_tier_edges(self):
        world = self.edge("cmaeg-engine", "cmaeg-http")
        document = world.documents["crates/cmaeg-engine/Cargo.toml"]
        document["dependencies"] = {"transport": {"package": "cmaeg-http", "path": "../cmaeg-http"}}
        self.assertCode(world, "TIER", "transport")
        self.assertPass(self.edge("CMAEG_Engine", "CMAEG_Core"))
        self.assertCode(self.edge("CMAEG_Engine", "CMA_SERVICE_AUTH"), "TIER")

    def test_unregistered_packages_and_external_cmaeg_dependencies(self):
        for name in ("cmaeg-unknown", "CMAEG_Unknown", "cmaeg_secret"):
            with self.subTest(name=name):
                world = World()
                world.local(name, directory="innocent-name")
                self.assertCode(world, "UNREGISTERED", dag.canonical_name(name))
        for name in ("cmaeg-unknown", "cmaeg-engine", "CMAEG_Engine", "cmaeg_engine"):
            world = World()
            world.local("cmaeg", f'[dependencies]\nplugin = {{ package = "{name}", version = "1" }}', [name])
            world.package(name)
            self.assertCode(world, "MEMBERSHIP", dag.canonical_name(name))


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.discover(str(Path(__file__).parent), pattern="*cmaeg_dag*.py")
    raise SystemExit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
