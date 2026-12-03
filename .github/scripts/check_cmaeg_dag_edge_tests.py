"""Cycle, self-dependency and manifest resolution regression cases."""

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import SECTIONS


class DagEdgeTests:
    def test_production_and_dev_cycles_report_the_path(self):
        for section in ("dependencies", "dev-dependencies", SECTIONS[5]):
            with self.subTest(section=section):
                self.crate("cmaeg-engine", '[dependencies]\ncmaeg-core = { path = "../cmaeg-core" }')
                self.crate("cmaeg-core", f'[{section}]\ncmaeg-engine = {{ path = "../cmaeg-engine" }}')
                self.check("dependency cycle: cmaeg-core -> cmaeg-engine -> cmaeg-core")

    def test_same_crate_dev_dependency_allows_test_support(self):
        for name in sorted(dag.ALLOW):
            with self.subTest(name=name):
                self.members.clear()
                self.crate(name, '[features]\ntest-support = []\n'
                           f'[dev-dependencies]\n{name} = {{ path = ".", features = ["test-support"] }}')
                self.check()

    def test_same_crate_dev_dependency_uses_resolved_package_name(self):
        for body in (
            '[dev-dependencies]\ncmaeg = { path = "." }',
            '[dev-dependencies]\nhelper = { package = "cmaeg", path = "." }',
            '[dev-dependencies.cmaeg]\npath = "."\nfeatures = ["test-support"]',
            '[dev-dependencies]\nCMAEG = { path = ".", default-features = false }',
        ):
            with self.subTest(body=body):
                self.crate("cmaeg", '[features]\ntest-support = []\n' + body)
                self.check()

    def test_self_cycle_rejected_outside_exact_dev_section(self):
        for section in (*SECTIONS, 'target.\'cfg(target_os = "linux")\'.dev-dependencies'):
            if section == "dev-dependencies":
                continue
            with self.subTest(section=section):
                self.crate("cmaeg", f'[{section}]\ncmaeg = {{ path = ".", features = ["test-support"] }}')
                errors = self.check("dependency cycle: cmaeg -> cmaeg")
                self.assertIn("dependency is not allowed by the tier rule", "\n".join(errors))

    def test_self_dev_dependency_requires_literal_dot_path(self):
        for spec in ('"0.1"', '{ version = "0.1" }', '{ path = "./" }',
                     '{ path = "../cmaeg" }', '{ path = "../cmaeg/." }'):
            with self.subTest(spec=spec):
                self.crate("cmaeg", f'[dev-dependencies]\ncmaeg = {spec}')
                errors = self.check("dependency cycle: cmaeg -> cmaeg")
                self.assertIn("dependency is not allowed by the tier rule", "\n".join(errors))

    def test_inherited_self_dev_dependency_is_not_exempt(self):
        self.crate("cmaeg", '[dev-dependencies]\ncmaeg = { workspace = true, features = ["test-support"] }')
        self.workspace('[workspace.dependencies]\ncmaeg = { path = "crates/cmaeg" }')
        _, errors = dag.check_repository(self.root)
        self.assertIn("dependency cycle: cmaeg -> cmaeg", errors)
        self.assertIn("dependency is not allowed by the tier rule", "\n".join(errors))

    def test_dev_self_dependency_does_not_hide_non_dev_self_cycle(self):
        for section in ("dependencies", "build-dependencies"):
            with self.subTest(section=section):
                self.crate("cmaeg", '[dev-dependencies]\ncmaeg = { path = "." }\n'
                           f'[{section}]\ncmaeg = {{ path = "." }}')
                errors = self.check("dependency cycle: cmaeg -> cmaeg")
                self.assertIn(f"[{section}] cmaeg -> cmaeg: dependency is not allowed", "\n".join(errors))

    def test_dev_self_dependency_does_not_hide_cross_crate_cycles(self):
        for section in SECTIONS:
            with self.subTest(section=section):
                self.crate("cmaeg-engine", '[dev-dependencies]\ncmaeg-engine = { path = "." }\n'
                           '[dependencies]\ncmaeg-core = { path = "../cmaeg-core" }')
                body = '[dev-dependencies]\ncmaeg-core = { path = "." }\n'
                if section != "dev-dependencies":
                    body += f'[{section}]\n'
                self.crate("cmaeg-core", body + 'cmaeg-engine = { path = "../cmaeg-engine" }')
                errors = self.check("dependency cycle: cmaeg-core -> cmaeg-engine -> cmaeg-core")
                self.assertIn("cmaeg-core -> cmaeg-engine: dependency is not allowed", "\n".join(errors))

    def test_dev_self_dependency_does_not_hide_shared_library_cycle(self):
        self.crate("cmaeg", '[dev-dependencies]\ncmaeg = { path = "." }\n'
                   '[dependencies]\ncmaeg-engine = { path = "../cmaeg-engine" }')
        self.crate("cmaeg-engine", '[dependencies]\n'
                   'cma-resource-execution-protocol = { path = "../cma-resource-execution-protocol" }')
        self.crate("cma-resource-execution-protocol", '[dev-dependencies]\ncmaeg = { path = "../cmaeg" }')
        errors = self.check("dependency cycle: cmaeg -> cmaeg-engine -> cma-resource-execution-protocol -> cmaeg")
        self.assertEqual(len(errors), 1)

    def test_reachable_shared_library_self_dependency_obeys_same_rule(self):
        self.crate("cmaeg", '[dependencies]\ncma-service-auth = { path = "../cma-service-auth" }')
        for section in ("dev-dependencies", "dependencies", "build-dependencies"):
            with self.subTest(section=section):
                self.crate("cma-service-auth", f'[{section}]\ncma-service-auth = {{ path = "." }}')
                expected = None if section == "dev-dependencies" else (
                    "dependency cycle: cma-service-auth -> cma-service-auth"
                )
                self.check(expected)

    def test_dev_self_dependency_keeps_all_external_bans(self):
        for name in sorted(dag.FORBIDDEN.keys() | dag.FORBIDDEN_PREFIXES.keys()):
            banned = dag.FORBIDDEN.get(name, set()) | {
                prefix + "future-addon" for prefix in dag.FORBIDDEN_PREFIXES.get(name, ())
            }
            for dependency in sorted(banned):
                for section in SECTIONS:
                    with self.subTest(name=name, dependency=dependency, section=section):
                        self.members.clear()
                        body = f'[dev-dependencies]\nhelper = {{ package = "{name}", path = "." }}\n'
                        if section != "dev-dependencies":
                            body += f'[{section}]\n'
                        body += f'{name} = {{ package = "{dependency}", version = "1" }}'
                        self.crate(name, body)
                        errors = self.check("forbidden third-party dependency")
                        self.assertEqual(len(errors), 1)
                        self.assertIn(f"{name} -> {dependency} (alias {name})", errors[0])

    def test_dev_self_dependency_keeps_registration_check(self):
        self.crate("cmaeg-unknown", '[dev-dependencies]\ncmaeg-unknown = { path = "." }')
        self.check("cmaeg-unknown: unregistered CMAEG crate")

    def test_dev_self_dependency_still_resolves_and_validates_source(self):
        for spec, expected in (
            ('{ package = "cmaeg-engine", path = "." }', "path contains cmaeg"),
            ('{ path = 0 }', "invalid path"),
            ('{ workspace = true, path = "." }', "overrides an inherited dependency source"),
        ):
            with self.subTest(spec=spec):
                self.crate("cmaeg", f'[dev-dependencies]\ncmaeg = {spec}')
                self.workspace('[workspace.dependencies]\ncmaeg = { path = "crates/cmaeg" }')
                with self.assertRaisesRegex(ValueError, expected):
                    dag.check_repository(self.root)

    def test_dev_self_dependency_cannot_point_to_another_copy(self):
        self.crate("cmaeg", directory="alternate")
        self.crate("cmaeg", '[dev-dependencies]\ncmaeg = { path = "../alternate" }')
        self.workspace()
        with self.assertRaisesRegex(ValueError, "does not point to workspace member"):
            dag.check_repository(self.root)

    def test_cli_accepts_dev_self_dependency_and_rejects_non_dev(self):
        for section, expected in (("dev-dependencies", 0), ("dependencies", 1),
                                  ("build-dependencies", 1)):
            with self.subTest(section=section):
                self.crate("cmaeg", f'[{section}]\ncmaeg = {{ path = "." }}')
                self.workspace()
                result = self.cli()
                self.assertEqual(result.returncode, expected, result.stderr)
                if expected:
                    self.assertIn("dependency cycle: cmaeg -> cmaeg", result.stderr)
                else:
                    self.assertIn("CMAEG DAG check passed", result.stdout)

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
