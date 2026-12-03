#!/usr/bin/env python3
"""Synthetic Cargo manifests exercise the gate without a Rust installation."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import check_cmaeg_dag as dag


SECTIONS = (
    "dependencies", "build-dependencies", "dev-dependencies",
    'target.\'cfg(target_os = "windows")\'.dependencies',
    'target.\'cfg(target_os = "linux")\'.build-dependencies',
    "target.wasm32-unknown-unknown.dev-dependencies",
    "build_dependencies", "dev_dependencies",
    'target.\'cfg(target_os = "linux")\'.build_dependencies',
    "target.wasm32-unknown-unknown.dev_dependencies",
)


class DagTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="cmaeg-dag-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.api = self.root / "api"
        self.api.mkdir()
        self.members = {}

    def crate(self, name, body="", directory=None):
        directory = directory or name
        path = self.api / "crates" / directory / "Cargo.toml"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f'[package]\nname = "{name}"\nversion = "0.1.0"\n{body}\n')
        self.members[name] = path
        return path

    def workspace(self, extra="", members=None):
        if members is None:
            members = [str(path.parent.relative_to(self.api)) for path in self.members.values()]
        (self.api / "Cargo.toml").write_text(
            f"[workspace]\nmembers = {json.dumps(members)}\n{extra}\n"
        )

    def check(self, expected=None):
        self.workspace()
        _, errors = dag.check_repository(self.root)
        if expected is None:
            self.assertEqual(errors, [])
        else:
            self.assertIn(expected, "\n".join(errors))
        return errors

    def edge(self, source, target, section="dependencies", spec=None):
        self.crate(target)
        spec = spec or f'{{ path = "../{target}" }}'
        self.crate(source, f'[{section}]\n"{target}" = {spec}')

    def cli(self):
        return subprocess.run(
            [sys.executable, "-B", str(dag.REPO / ".github/scripts/check_cmaeg_dag.py"),
             str(self.root)],
            env={**os.environ, "PATH": ""}, capture_output=True, text=True,
        )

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
            "cmaeg-storage": ["cmaeg-core", "cmaeg-engine", "cma-service-auth",
                              "cma-service-migrations", "cma-resource-execution-protocol"],
            "cmaeg-media": ["cmaeg-storage"],
            "cmaeg-providers": ["cmaeg-storage"],
            "cmaeg-console": ["cmaeg-storage"],
            "cmaeg-github": ["cmaeg-storage"],
            "cmaeg-discord": ["cmaeg-media"],
            "cmaeg-whatsapp": ["cmaeg-media"],
            "cmaeg-lark": ["cmaeg-media"],
            "cmaeg-telegram": ["cmaeg-media"],
            "cmaeg-delivery": ["cmaeg-discord", "cmaeg-whatsapp", "cmaeg-lark", "cmaeg-telegram"],
            "cmaeg-tools": ["cmaeg-delivery", "cmaeg-providers"],
            "cmaeg-execution": ["cmaeg-delivery", "cmaeg-providers", "cmaeg-media"],
            "cmaeg-ingress": ["cmaeg-execution", "cmaeg-github", "cmaeg-discord"],
            "cmaeg-http": ["cmaeg-ingress", "cmaeg-tools", "cmaeg-console"],
        }
        edges["cmaeg"] = list(edges)
        for name, dependencies in edges.items():
            body = "[dependencies]\n" + "\n".join(
                f'"{dependency}" = {{ path = "../{dependency}" }}' for dependency in dependencies
            )
            self.crate(name, body)
        self.check()

    def test_valid_downward_test_support_in_every_section(self):
        for section in SECTIONS:
            with self.subTest(section=section):
                self.edge("cmaeg-execution", "cmaeg-engine", section,
                          '{ path = "../cmaeg-engine", features = ["test-support"] }')
                self.check()

    def test_reverse_dependency_rejected_in_every_section(self):
        for section in SECTIONS:
            with self.subTest(section=section):
                self.edge("cmaeg-engine", "cmaeg-execution", section)
                errors = self.check("cmaeg-engine -> cmaeg-execution")
                self.assertIn("[" + section.replace("'", "") + "]", "\n".join(errors))
                self.assertIn("not allowed", "\n".join(errors))

    def test_core_rejects_every_workspace_dependency(self):
        for target in ("cmaeg-engine", "cma-service-auth", "synthetic-library"):
            with self.subTest(target=target):
                self.edge("cmaeg-core", target)
                self.check("not allowed")

    def test_cross_platform_horizontal_edges_rejected(self):
        platforms = ("cmaeg-discord", "cmaeg-whatsapp", "cmaeg-lark", "cmaeg-telegram")
        for source in platforms:
            for target in platforms:
                if source != target:
                    with self.subTest(source=source, target=target):
                        self.edge(source, target)
                        self.check(f"{source} -> {target}: dependency is not allowed")

    def test_other_tier_two_horizontal_edges_rejected(self):
        for source, target in (
            ("cmaeg-media", "cmaeg-discord"), ("cmaeg-providers", "cmaeg-media"),
            ("cmaeg-console", "cmaeg-github"), ("cmaeg-github", "cmaeg-media"),
            ("cmaeg-discord", "cmaeg-providers"),
        ):
            with self.subTest(source=source, target=target):
                self.edge(source, target)
                self.check(f"{source} -> {target}: dependency is not allowed")

    def test_higher_tier_boundaries_rejected(self):
        for source, targets in {
            "cmaeg-storage": ["cmaeg-media", "cmaeg-http"],
            "cmaeg-delivery": ["cmaeg-providers", "cmaeg-tools", "cmaeg-execution"],
            "cmaeg-tools": ["cmaeg-execution", "cmaeg-ingress", "cmaeg-http", "cmaeg-console"],
            "cmaeg-execution": ["cmaeg-tools", "cmaeg-ingress", "cmaeg-http", "cmaeg-console",
                                "cmaeg-discord", "cmaeg-github"],
            "cmaeg-ingress": ["cmaeg-tools", "cmaeg-http", "cmaeg-console", "cmaeg"],
            "cmaeg-http": ["cmaeg"],
        }.items():
            for target in targets:
                with self.subTest(source=source, target=target):
                    self.edge(source, target)
                    self.check(f"{source} -> {target}: dependency is not allowed")

    def test_shared_library_allowlists_are_not_global(self):
        for source, target in (
            ("cmaeg-engine", "cma-service-auth"),
            ("cmaeg-engine", "cma-service-migrations"),
            ("cmaeg-storage", "cma-effective-config"),
            ("cmaeg-http", "cma-effective-config"),
            ("cmaeg", "synthetic-library"),
        ):
            with self.subTest(source=source, target=target):
                self.edge(source, target)
                self.check(f"{source} -> {target}: dependency is not allowed")

    def test_control_plane_dependencies_rejected(self):
        for target in ("cma", "layer1-public", "layer2-core", "layer3-adapter", "layer4-runtime"):
            with self.subTest(target=target):
                self.edge("cmaeg", target)
                self.check(f"cmaeg -> {target}: dependency is not allowed")

    def test_third_party_bans_in_every_section(self):
        for source, targets in {
            "cmaeg-core": ["axum", "mongodb", "reqwest", "utoipa", "utoipa-swagger-ui",
                           "utoipa-axum", "utoipa-rapidoc", "utoipa-future-addon", "utoipagen"],
            "cmaeg-engine": ["mongodb", "axum", "reqwest", "tokio-tungstenite", "seccompiler"],
            "cmaeg-storage": ["axum", "reqwest", "utoipa", "utoipa-swagger-ui",
                              "utoipa-axum", "utoipa-redoc", "utoipa-future-addon", "utoipagen"],
            "cmaeg-github": ["axum"],
            "cmaeg-execution": ["axum"],
            "cmaeg-console": ["utoipa", "meteroid-utoipa", "utoipa-axum", "meteroid-utoipa-axum"],
        }.items():
            for target in targets:
                for section in SECTIONS:
                    for alias in (target, "renamed"):
                        spec = '"1"' if alias == target else f'{{ package = "{target}", version = "1" }}'
                        for inherited in (False, True):
                            with self.subTest(source=source, target=target, section=section,
                                              alias=alias, inherited=inherited):
                                self.members.clear()
                                if inherited:
                                    body = f'[{section}]\n{alias}.workspace = true'
                                    extra = f'[workspace.dependencies]\n{alias} = {spec}'
                                else:
                                    body = f'[{section}]\n{alias} = {spec}'
                                    extra = ""
                                self.crate(source, body)
                                self.workspace(extra)
                                _, errors = dag.check_repository(self.root)
                                normalized_section = section.replace("'", "")
                                context = f"crates/{source}/Cargo.toml [{normalized_section}] {source} -> {target}"
                                if alias != target:
                                    context += f" (alias {alias})"
                                self.assertEqual(errors, [f"{context}: forbidden third-party dependency"])

    def test_third_party_bans_normalize_names(self):
        for source, targets in {
            "cmaeg-core": ["AXUM", "MONGODB", "REQWEST", "UTOIPA", "UTOIPA_SWAGGER_UI"],
            "cmaeg-storage": ["AXUM", "REQWEST", "UTOIPA", "UTOIPA_AXUM"],
            "cmaeg-engine": ["tokio_tungstenite", "TOKIO_TUNGSTENITE", "AXUM"],
            "cmaeg-console": ["meteroid_utoipa", "METEROID_UTOIPA", "UTOIPA_AXUM",
                              "METEROID_UTOIPA_AXUM"],
        }.items():
            for target in targets:
                for spec in ('"1"', f'{{ package = "{target}", version = "1" }}'):
                    with self.subTest(source=source, target=target, spec=spec):
                        self.members.clear()
                        alias = target if spec == '"1"' else "renamed"
                        self.crate(source, f'[dependencies]\n{alias} = {spec}')
                        errors = self.check("forbidden third-party dependency")
                        self.assertTrue(any(target.lower().replace("_", "-") in error
                                            and "forbidden third-party dependency" in error
                                            for error in errors))

    def test_console_inherited_utoipa_axum_dependencies_rejected(self):
        for alias, spec in (
            ("utoipa-axum", '"1"'),
            ("meteroid-utoipa-axum", '"1"'),
            ("utoipa-axum", '{ package = "meteroid-utoipa-axum", version = "1" }'),
        ):
            with self.subTest(alias=alias, spec=spec):
                self.crate("cmaeg-console", f'[dependencies]\n{alias} = {{ workspace = true }}')
                self.workspace(f'[workspace.dependencies]\n{alias} = {spec}')
                _, errors = dag.check_repository(self.root)
                self.assertIn("forbidden third-party dependency", "\n".join(errors))

    def test_inherited_dependency_names_are_normalized(self):
        for source, alias, inherited_alias, spec in (
            ("CMAEG_Core", "WEB", "web", '{ package = "AXUM", version = "1" }'),
            ("CMAEG_Core", "DATABASE", "database", '{ package = "MONGODB", version = "1" }'),
            ("CMAEG_Core", "SCHEMA_UI", "schema-ui", '{ package = "UTOIPA_SWAGGER_UI", version = "1" }'),
            ("CMAEG_Storage", "CLIENT", "client", '{ package = "REQWEST", version = "1" }'),
            ("CMAEG_Storage", "SCHEMA", "schema", '{ package = "UTOIPA_AXUM", version = "1" }'),
            ("CMAEG_Engine", "TOKIO_TUNGSTENITE", "tokio-tungstenite", '"1"'),
            ("CMAEG_Console", "METEROID_UTOIPA", "meteroid-utoipa", '"1"'),
            ("CMAEG_Console", "UTOIPA_AXUM", "utoipa-axum",
             '{ package = "METEROID_UTOIPA_AXUM", version = "1" }'),
        ):
            with self.subTest(source=source, alias=alias):
                self.members.clear()
                self.crate(source, f'[dependencies]\n{alias} = {{ workspace = true }}')
                self.workspace(f'[workspace.dependencies]\n{inherited_alias} = {spec}')
                _, errors = dag.check_repository(self.root)
                self.assertIn("forbidden third-party dependency", "\n".join(errors))

    def test_allowed_third_party_dependencies(self):
        for name, dependency in (("cmaeg-engine", "serde"), ("cmaeg-storage", "mongodb"),
                                 ("cmaeg-console", "axum"), ("cmaeg-http", "axum")):
            self.crate(name, f'[dependencies]\n{dependency} = "1"')
        self.check()

    def test_core_and_storage_allowed_dependencies_in_every_section(self):
        for source, targets in {
            "cmaeg-core": ("serde", "serde_json", "mockall", "not-utoipa", "axum-extra", "reqwest-middleware"),
            "cmaeg-storage": ("mongodb", "serde", "mockall", "not-utoipa", "axum-extra", "reqwest-middleware"),
        }.items():
            for target in targets:
                for section in SECTIONS:
                    for inherited in (False, True):
                        with self.subTest(source=source, target=target, section=section, inherited=inherited):
                            self.members.clear()
                            spec = f'{{ package = "{target}", version = "1" }}'
                            if inherited:
                                self.crate(source, f'[{section}]\nhelper = {{ workspace = true }}')
                                self.workspace(f'[workspace.dependencies]\nhelper = {spec}')
                            else:
                                self.crate(source, f'[{section}]\nhelper = {spec}')
                                self.workspace()
                            self.assertEqual(dag.check_repository(self.root)[1], [])

    def test_third_party_bans_use_package_name_not_alias(self):
        for source in ("cmaeg-core", "cmaeg-storage"):
            for alias in ("axum", "mongodb", "reqwest", "utoipa", "utoipa-swagger-ui"):
                for inherited in (False, True):
                    with self.subTest(source=source, alias=alias, inherited=inherited):
                        self.members.clear()
                        spec = '{ package = "serde", version = "1" }'
                        if inherited:
                            self.crate(source, f'[dependencies]\n{alias} = {{ workspace = true }}')
                            self.workspace(f'[workspace.dependencies]\n{alias} = {spec}')
                        else:
                            self.crate(source, f'[dependencies]\n{alias} = {spec}')
                            self.workspace()
                        self.assertEqual(dag.check_repository(self.root)[1], [])

    def test_existing_schema_workspace_package_remains_allowed(self):
        for source in ("cmaeg-core", "cmaeg-engine"):
            self.crate(source, '[dependencies]\nutoipa = { workspace = true }')
        self.workspace('[workspace.dependencies]\nutoipa = { package = "meteroid-utoipa", version = "5" }')
        self.assertEqual(dag.check_repository(self.root)[1], [])

    def test_core_and_storage_reject_workspace_meteroid_utoipa_packages(self):
        for source, alias in (
            ("cmaeg-core", "utoipa-axum"),
            ("cmaeg-storage", "utoipa"),
            ("cmaeg-storage", "utoipa-axum"),
        ):
            with self.subTest(source=source, alias=alias):
                self.members.clear()
                self.crate(source, f'[dependencies]\n{alias} = {{ workspace = true }}')
                self.workspace(
                    '[workspace.dependencies]\n'
                    'utoipa = { package = "meteroid-utoipa", version = "5.6", features = ["axum_extras"] }\n'
                    'utoipa-axum = { package = "meteroid-utoipa-axum", version = "0.2" }'
                )
                _, errors = dag.check_repository(self.root)
                self.assertIn(
                    f"{source} -> meteroid-{alias} (alias {alias}): forbidden third-party dependency",
                    "\n".join(errors),
                )

    def test_engine_utoipa_policy_is_unchanged(self):
        for dependency in ("utoipa", "utoipa-axum", "utoipa-swagger-ui"):
            with self.subTest(dependency=dependency):
                self.crate("cmaeg-engine", f'[dependencies]\n{dependency} = "1"')
                self.check()

    def test_unused_workspace_forbidden_dependencies_are_allowed(self):
        self.crate("cmaeg-core")
        self.crate("cmaeg-storage")
        self.workspace('[workspace.dependencies]\naxum = "1"\nmongodb = "1"\nreqwest = "1"\n'
                       'schema = { package = "utoipa-swagger-ui", version = "1" }')
        self.assertEqual(dag.check_repository(self.root)[1], [])

    def test_core_and_storage_renamed_dependency_subtables_rejected(self):
        for source, targets in {
            "cmaeg-core": ("axum", "mongodb", "reqwest", "utoipa", "utoipa-swagger-ui"),
            "cmaeg-storage": ("axum", "reqwest", "utoipa", "utoipa-axum"),
        }.items():
            for target in targets:
                for section in SECTIONS:
                    with self.subTest(source=source, target=target, section=section):
                        self.members.clear()
                        self.crate(source, f'[{section}.renamed]\npackage = "{target}"\nversion = "1"')
                        self.check(f"{source} -> {target} (alias renamed): forbidden third-party dependency")

    def test_core_and_storage_optional_forbidden_dependencies_rejected(self):
        for source, targets in {
            "cmaeg-core": ("axum", "mongodb", "reqwest", "utoipa", "utoipa-swagger-ui"),
            "cmaeg-storage": ("axum", "reqwest", "utoipa", "utoipa-axum"),
        }.items():
            for target in targets:
                for inherited in (False, True):
                    with self.subTest(source=source, target=target, inherited=inherited):
                        self.members.clear()
                        spec = f'{{ package = "{target}", version = "1" }}'
                        if inherited:
                            self.crate(source, '[dependencies]\nrenamed = { workspace = true, optional = true }')
                            self.workspace(f'[workspace.dependencies]\nrenamed = {spec}')
                        else:
                            self.crate(source, f'[dependencies.renamed]\npackage = "{target}"\nversion = "1"\noptional = true')
                            self.workspace()
                        _, errors = dag.check_repository(self.root)
                        self.assertIn(f"{source} -> {target} (alias renamed): forbidden third-party dependency",
                                      "\n".join(errors))

    def test_renamed_optional_forbidden_dependency(self):
        self.crate("cmaeg-engine", '[dependencies]\ntransport = { package = "axum", version = "1", optional = true }')
        errors = self.check("forbidden third-party dependency")
        self.assertIn("(alias transport)", "\n".join(errors))

    def test_inherited_renamed_forbidden_dependency(self):
        self.crate("cmaeg-engine", '[dev-dependencies]\ndatabase.workspace = true')
        self.workspace('[workspace.dependencies]\ndatabase = { package = "mongodb", version = "1" }')
        _, errors = dag.check_repository(self.root)
        self.assertIn("cmaeg-engine -> mongodb (alias database): forbidden", "\n".join(errors))

    def test_inherited_paths_resolve_relative_to_workspace(self):
        self.crate("cmaeg-core")
        self.crate("cmaeg-engine", '[dependencies]\nprotocol = { workspace = true, features = ["test-support"] }')
        self.workspace('[workspace.dependencies]\nprotocol = { package = "cmaeg-core", path = "crates/cmaeg-core" }')
        self.assertEqual(dag.check_repository(self.root)[1], [])

    def test_renamed_reverse_dependency_in_dependency_subtable(self):
        self.crate("cmaeg-http")
        self.crate("cmaeg-engine", '[dependencies.transport]\npackage = "cmaeg-http"\npath = "../cmaeg-http"')
        self.check("cmaeg-engine -> cmaeg-http (alias transport): dependency is not allowed")

    def test_unregistered_member_fails_closed_even_when_directory_differs(self):
        self.crate("cmaeg-unknown", directory="innocent-name")
        self.check("cmaeg-unknown: unregistered CMAEG crate")

    def test_unregistered_dependency_fails_closed(self):
        self.crate("cmaeg", '[dependencies]\nplugin = { package = "cmaeg-unknown", version = "1" }')
        self.check("cmaeg -> cmaeg-unknown (alias plugin): unregistered")

    def test_unregistered_names_are_normalized(self):
        self.crate("cmaeg-core")
        for name in ("cmaeg_secret", "CMAEG_Unknown"):
            for body in (
                f'[dependencies]\n{name} = "1"',
                f'[dependencies]\nplugin = {{ package = "{name}", version = "1" }}',
            ):
                with self.subTest(name=name, body=body):
                    self.crate("cmaeg", body)
                    errors = self.check("unregistered CMAEG crate")
                    self.assertTrue(any(name.lower().replace("_", "-") in error
                                        and "unregistered CMAEG crate" in error for error in errors))
            with self.subTest(member=name):
                self.crate("cmaeg")
                self.crate(name)
                self.check(f'{name.lower().replace("_", "-")}: unregistered CMAEG crate')
                self.members.pop(name)

    def test_normalized_workspace_edges_obey_tiers(self):
        self.crate("CMAEG_Core")
        self.crate("CMAEG_Engine", '[dependencies]\ncmaeg_core = { path = "../CMAEG_Core" }')
        self.check()
        self.crate("CMA_SERVICE_AUTH")
        self.crate("CMAEG_Engine", '[dependencies]\ncma_service_auth = "1"')
        errors = self.check("dependency is not allowed")
        self.assertIn("cmaeg-engine -> cma-service-auth", "\n".join(errors))

    def test_normalized_shared_library_cycle_rejected(self):
        self.crate("cmaeg-core")
        self.crate("CMAEG_Storage", '[dependencies]\ncma_service_auth = "1"')
        self.crate("CMA_SERVICE_AUTH", '[dev-dependencies]\ncmaeg_storage = "1"')
        self.check("dependency cycle: cmaeg-storage -> cma-service-auth -> cmaeg-storage")

    def test_registered_cmaeg_dependency_cannot_escape_workspace(self):
        for dependency in ("cmaeg-engine", "cmaeg_engine", "CMAEG_Engine"):
            with self.subTest(dependency=dependency):
                self.crate("cmaeg", f'[dependencies]\n{dependency} = "1"')
                self.check("CMAEG dependency must be a workspace member")

    def test_unregistered_implicit_path_member_fails_closed(self):
        self.crate("cmaeg-core")
        self.crate("cmaeg-unknown")
        self.crate("cma", '[dev-dependencies]\ncmaeg-unknown = { path = "../cmaeg-unknown" }')
        self.workspace(members=["crates/cmaeg-core", "crates/cma"])
        self.assertIn("cma -> cmaeg-unknown: unregistered", "\n".join(dag.check_repository(self.root)[1]))

    def test_production_and_dev_cycles_report_the_path(self):
        for section in ("dependencies", "dev-dependencies", SECTIONS[5]):
            with self.subTest(section=section):
                self.crate("cmaeg-engine", '[dependencies]\ncmaeg-core = { path = "../cmaeg-core" }')
                self.crate("cmaeg-core", f'[{section}]\ncmaeg-engine = {{ path = "../cmaeg-engine" }}')
                self.check("dependency cycle: cmaeg-core -> cmaeg-engine -> cmaeg-core")

    def test_self_cycle_rejected(self):
        self.crate("cmaeg-engine", '[dev-dependencies]\ncmaeg-engine = { path = "." }')
        self.check("dependency cycle: cmaeg-engine -> cmaeg-engine")

    def test_cycle_through_shared_library_rejected(self):
        self.crate("cmaeg-storage", '[dependencies]\ncma-service-auth = { path = "../cma-service-auth" }')
        self.crate("cma-service-auth", '[dev-dependencies]\ncmaeg-storage = { path = "../cmaeg-storage" }')
        self.check("dependency cycle: cmaeg-storage -> cma-service-auth -> cmaeg-storage")

    def test_workspace_globs_and_exclusions(self):
        self.crate("cmaeg-core")
        self.crate("cmaeg-unknown")
        self.workspace('exclude = ["crates/cmaeg-unknown"]', members=["crates/*"])
        self.assertEqual(dag.check_repository(self.root), (["cmaeg-core"], []))
        self.workspace(members=["crates/*"])
        self.assertIn("unregistered", "\n".join(dag.check_repository(self.root)[1]))

    def test_root_package_is_a_workspace_member(self):
        (self.api / "Cargo.toml").write_text('[package]\nname = "cmaeg-unknown"\n[workspace]\nmembers = []')
        self.assertIn("unregistered", "\n".join(dag.check_repository(self.root)[1]))

    def test_missing_member_and_empty_workspace_fail_closed(self):
        self.workspace(members=["crates/missing"])
        with self.assertRaisesRegex(ValueError, "member does not exist"):
            dag.check_repository(self.root)
        self.workspace()
        with self.assertRaisesRegex(ValueError, "no CMAEG members"):
            dag.check_repository(self.root)

    def test_missing_manifest_fails_closed(self):
        self.crate("cmaeg-core").unlink()
        self.workspace()
        with self.assertRaises(OSError):
            dag.check_repository(self.root)

    def test_invalid_toml_and_dependency_tables_fail_closed(self):
        for body in ("[dependencies", "dependencies = []"):
            with self.subTest(body=body):
                path = self.crate("cmaeg-core")
                path.write_text(body + '\n[package]\nname = "cmaeg-core"')
                self.workspace()
                with self.assertRaises(ValueError):
                    dag.check_repository(self.root)

    def test_missing_inherited_dependency_and_source_override_fail_closed(self):
        for spec in ("{ workspace = true }", '{ workspace = true, package = "serde" }'):
            with self.subTest(spec=spec):
                self.crate("cmaeg-engine", f"[dependencies]\ntransport = {spec}")
                self.workspace()
                if "package" in spec:
                    self.workspace('[workspace.dependencies]\ntransport = { package = "axum", version = "1" }')
                with self.assertRaises(ValueError):
                    dag.check_repository(self.root)

    def test_path_cannot_disguise_another_package(self):
        self.crate("cmaeg-http")
        self.crate("cmaeg-engine", '[dependencies]\ncmaeg-core = { path = "../cmaeg-http" }')
        self.workspace()
        with self.assertRaisesRegex(ValueError, "path contains cmaeg-http"):
            dag.check_repository(self.root)

    def test_duplicate_package_names_fail_closed(self):
        self.crate("cmaeg-core", directory="first")
        self.crate("cmaeg-core", directory="second")
        self.workspace(members=["crates/*"])
        with self.assertRaisesRegex(ValueError, "duplicate workspace package"):
            dag.check_repository(self.root)

    def test_normalized_duplicate_package_names_fail_closed(self):
        self.crate("cmaeg-core")
        self.crate("CMAEG_Core")
        self.workspace()
        with self.assertRaisesRegex(ValueError, "duplicate workspace package"):
            dag.check_repository(self.root)

    def test_normalized_duplicate_workspace_aliases_fail_closed(self):
        self.crate("cmaeg-console", '[dependencies]\nutoipa_axum = { workspace = true }')
        self.workspace('[workspace.dependencies]\nutoipa-axum = "1"\n'
                       'UTOIPA_AXUM = { package = "serde", version = "1" }')
        with self.assertRaisesRegex(ValueError, "duplicate workspace dependency"):
            dag.check_repository(self.root)

    def test_path_cannot_substitute_a_different_copy_of_a_member(self):
        self.crate("cmaeg-core", directory="alternate")
        self.crate("cmaeg-core")
        self.crate("cmaeg-engine", '[dependencies]\ncmaeg-core = { path = "../alternate" }')
        self.workspace()
        with self.assertRaisesRegex(ValueError, "does not point to workspace member"):
            dag.check_repository(self.root)

    def test_local_shared_library_cannot_escape_workspace(self):
        self.crate("cma-service-auth")
        self.crate("cmaeg-engine", '[dependencies]\ncma-service-auth = { path = "../cma-service-auth" }')
        self.workspace(members=["crates/cmaeg-engine"])
        self.assertIn("local dependency must be a workspace member", "\n".join(dag.check_repository(self.root)[1]))

    def test_cli_succeeds_without_cargo_or_external_tools(self):
        self.crate("cmaeg-core")
        self.workspace()
        result = self.cli()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("1 crates (cmaeg-core)", result.stdout)

    def test_cli_reports_violations_and_parse_errors(self):
        path = self.crate("cmaeg-engine", '[dependencies]\naxum = "1"')
        self.workspace()
        result = self.cli()
        self.assertEqual(result.returncode, 1)
        self.assertIn("forbidden third-party dependency", result.stderr)
        path.write_text("[broken")
        result = self.cli()
        self.assertEqual(result.returncode, 1)
        self.assertIn("CMAEG DAG error:", result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_real_repository(self):
        members, errors = dag.check_repository(dag.REPO)
        self.assertEqual(errors, [])
        self.assertTrue({"cmaeg", "cmaeg-core", "cmaeg-engine", "cmaeg-execution", "cmaeg-http"} <= set(members))


if __name__ == "__main__":
    unittest.main()
