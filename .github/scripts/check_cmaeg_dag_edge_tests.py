"""Cycle, self-dependency and path identity regression cases."""

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, SECTIONS, World
import unittest


class DagEdgeTests(Assertions):
    def test_production_and_dev_cycles_report_the_path(self):
        for section in ("dependencies", "dev-dependencies", SECTIONS[5]):
            with self.subTest(section=section):
                world = World()
                world.local("cmaeg-engine", '[dependencies]\ncmaeg-core = { path = "../cmaeg-core" }', ["cmaeg-core"])
                world.local("cmaeg-core", f'[{section}]\ncmaeg-engine = {{ path = "../cmaeg-engine" }}', ["cmaeg-engine"])
                self.assertCode(world, "CYCLE", "cmaeg-core -> cmaeg-engine -> cmaeg-core")

    def test_same_crate_dev_dependency_allows_test_support(self):
        for name in sorted(dag.ALLOW):
            with self.subTest(name=name):
                world = World()
                world.local(name, '[features]\ntest-support = []\n'
                            f'[dev-dependencies]\n{name} = {{ path = ".", features = ["test-support"] }}')
                self.assertPass(world)
                model = world.model()
                identity = model.members[name]
                self.assertIn("test-support", model.closure(identity).features[identity])

    def test_same_crate_dev_dependency_uses_resolved_package_name(self):
        for body in (
            '[dev-dependencies]\ncmaeg = { path = "." }',
            '[dev-dependencies]\nhelper = { package = "cmaeg", path = "." }',
            '[dev-dependencies.cmaeg]\npath = "."\nfeatures = ["test-support"]',
            '[dev-dependencies]\nCMAEG = { path = ".", default-features = false }',
        ):
            with self.subTest(body=body):
                world = World()
                world.local("cmaeg", '[features]\ntest-support = []\n' + body)
                self.assertPass(world)

    def test_self_cycle_rejected_outside_exact_dev_section(self):
        for section in (*SECTIONS, 'target.\'cfg(target_os = "linux")\'.dev-dependencies'):
            if section == "dev-dependencies":
                continue
            with self.subTest(section=section):
                world = World()
                world.local("cmaeg", '[features]\ntest-support = []\n'
                            f'[{section}]\ncmaeg = {{ path = ".", features = ["test-support"] }}')
                self.assertCode(world, "CYCLE", "cmaeg -> cmaeg")
                self.assertCode(world, "TIER")

    def test_self_dev_dependency_requires_literal_dot_path(self):
        for spec in ('"0.1"', '{ version = "0.1" }', '{ path = "./" }',
                     '{ path = "../cmaeg" }', '{ path = "../cmaeg/." }'):
            with self.subTest(spec=spec):
                world = World()
                world.local("cmaeg", f'[dev-dependencies]\ncmaeg = {spec}')
                self.assertCode(world, "CYCLE", "cmaeg -> cmaeg")
                self.assertCode(world, "TIER")

    def test_inherited_self_dev_dependency_is_not_exempt(self):
        world = World()
        world.local("cmaeg", '[features]\ntest-support = []\n'
                    '[dev-dependencies]\ncmaeg = { workspace = true, features = ["test-support"] }')
        world.workspace["workspace"]["dependencies"] = {"cmaeg": {"path": "crates/cmaeg"}}
        self.assertCode(world, "CYCLE", "cmaeg -> cmaeg")
        self.assertCode(world, "TIER")

    def test_dev_self_dependency_does_not_hide_non_dev_self_cycle(self):
        for section in ("dependencies", "build-dependencies"):
            with self.subTest(section=section):
                world = World()
                world.local("cmaeg", '[dev-dependencies]\ncmaeg = { path = "." }\n'
                            f'[{section}]\ncmaeg = {{ path = "." }}')
                self.assertCode(world, "CYCLE", "cmaeg -> cmaeg")
                self.assertCode(world, "TIER", section)

    def test_dev_self_dependency_does_not_hide_cross_crate_cycles(self):
        for section in SECTIONS:
            with self.subTest(section=section):
                world = World()
                world.local("cmaeg-engine", '[dev-dependencies]\ncmaeg-engine = { path = "." }\n'
                            '[dependencies]\ncmaeg-core = { path = "../cmaeg-core" }', ["cmaeg-core"])
                body = '[dev-dependencies]\ncmaeg-core = { path = "." }\n'
                if section != "dev-dependencies":
                    body += f'[{section}]\n'
                world.local("cmaeg-core", body + 'cmaeg-engine = { path = "../cmaeg-engine" }', ["cmaeg-engine"])
                self.assertCode(world, "CYCLE", "cmaeg-core -> cmaeg-engine -> cmaeg-core")
                self.assertCode(world, "TIER")

    def test_dev_self_dependency_does_not_hide_shared_library_cycle(self):
        world = World()
        world.local("cmaeg", '[dev-dependencies]\ncmaeg = { path = "." }\n'
                    '[dependencies]\ncmaeg-engine = { path = "../cmaeg-engine" }', ["cmaeg-engine"])
        world.local("cmaeg-engine", '[dependencies]\n'
                    'cma-resource-execution-protocol = { path = "../cma-resource-execution-protocol" }',
                    ["cma-resource-execution-protocol"])
        world.local("cma-resource-execution-protocol", '[dev-dependencies]\ncmaeg = { path = "../cmaeg" }', ["cmaeg"])
        report = self.assertCode(world, "CYCLE", "cmaeg -> cmaeg-engine -> cma-resource-execution-protocol -> cmaeg")
        self.assertEqual(len(report.diagnostics), 1)

    def test_reachable_shared_library_self_dependency_obeys_same_rule(self):
        for section in ("dev-dependencies", "dependencies", "build-dependencies"):
            with self.subTest(section=section):
                world = World()
                world.local("cmaeg", '[dependencies]\ncma-service-auth = { path = "../cma-service-auth" }', ["cma-service-auth"])
                world.local("cma-service-auth", f'[{section}]\ncma-service-auth = {{ path = "." }}')
                if section == "dev-dependencies":
                    self.assertPass(world)
                else:
                    self.assertCode(world, "CYCLE", "cma-service-auth -> cma-service-auth")

    def test_dev_self_dependency_keeps_external_bans_and_storage_exception(self):
        bans = {name: set(names) for name, names in dag.POLICY["unconditional_forbidden"].items()}
        for leaf in dag.LEAVES:
            bans.setdefault(leaf, set()).update(dag.POLICY["leaf_forbidden_exact"])
        for name in dag.LEAVES | dag.GATED:
            bans.setdefault(name, set()).update(prefix + "-future-addon" for prefix in dag.SCHEMA_PREFIXES)
        for name, dependencies in sorted(bans.items()):
            for dependency in sorted(dependencies):
                for section in SECTIONS:
                    with self.subTest(name=name, dependency=dependency, section=section):
                        world = World()
                        body = f'[dev-dependencies]\nhelper = {{ package = "{name}", path = "." }}\n'
                        if section != "dev-dependencies":
                            body += f'[{section}]\n'
                        body += f'{name} = {{ package = "{dependency}", version = "1" }}'
                        document = world.local(name, body, [dependency])
                        if name in dag.GATED:
                            document["features"] = {"openapi": []}
                        world.package(dependency)
                        report = world.check()
                        if (name, dependency) == ("cmaeg-storage", "mongodb"):
                            self.assertTrue(report.ok, report.diagnostics)
                            continue
                        self.assertFalse(report.ok)
                        codes = {d.code for d in report.diagnostics}
                        self.assertFalse(codes & {"TIER", "CYCLE"})
                        self.assertTrue(codes & {"FORBIDDEN", "LEAF_PURITY", "SCHEMA_DEFAULT"})
                        self.assertIn(dependency, str(report.diagnostics))

    def test_dev_self_dependency_keeps_registration_check(self):
        world = World()
        world.local("cmaeg-unknown", '[dev-dependencies]\ncmaeg-unknown = { path = "." }')
        self.assertCode(world, "UNREGISTERED", "cmaeg-unknown")

    def test_dev_self_dependency_still_resolves_and_validates_source(self):
        for spec, expected in (
            ('{ package = "cmaeg-engine", path = "." }', "path contains cmaeg"),
            ('{ path = 0 }', "invalid dependency path"),
            ('{ workspace = true, path = "." }', "overrides an inherited dependency source"),
        ):
            with self.subTest(spec=spec):
                world = World()
                world.local("cmaeg", f'[dev-dependencies]\ncmaeg = {spec}')
                world.workspace["workspace"]["dependencies"] = {"cmaeg": {"path": "crates/cmaeg"}}
                with self.assertRaisesRegex(dag.InputError, expected):
                    world.check()

    def test_path_cannot_substitute_another_copy_of_a_member(self):
        for section, source in (("dev-dependencies", "cmaeg-core"), ("dependencies", "cmaeg-engine")):
            with self.subTest(section=section):
                world = World()
                document = world.local("cmaeg-core")
                world.documents["crates/alternate/Cargo.toml"] = document
                if source == "cmaeg-core":
                    document[section] = {"cmaeg-core": {"path": "../alternate"}}
                else:
                    world.local(source, f'[{section}]\ncmaeg-core = {{ path = "../alternate" }}', ["cmaeg-core"])
                with self.assertRaisesRegex(dag.InputError, "duplicate workspace package"):
                    world.check()

    def test_path_cannot_disguise_another_package(self):
        world = World()
        world.local("cmaeg-http")
        world.local("cmaeg-engine", '[dependencies]\ncmaeg-core = { path = "../cmaeg-http" }', ["cmaeg-http"])
        with self.assertRaisesRegex(dag.InputError, "path contains cmaeg-http"):
            world.check()

    def test_duplicate_workspace_package_names_fail_closed(self):
        for name in ("cmaeg-core", "CMAEG_Core"):
            world = World()
            world.local("cmaeg-core", directory="first")
            world.documents["crates/second/Cargo.toml"] = {"package": {"name": name, "version": "0.1.0"}}
            world.workspace["workspace"]["members"].append("crates/second")
            with self.assertRaisesRegex(dag.InputError, "duplicate workspace package"):
                world.check()

    def test_excluded_local_shared_library_and_cmaeg_members_fail_closed(self):
        for dependency in ("cma-service-auth", "cmaeg-unknown"):
            world = World()
            world.local(dependency)
            world.local("cmaeg", f'[dependencies]\n{dependency} = {{ path = "../{dependency}" }}', [dependency])
            world.workspace["workspace"]["members"] = ["crates/cmaeg"]
            world.workspace["workspace"]["exclude"] = [f"crates/{dependency}"]
            with self.assertRaisesRegex(dag.InputError, "local dependency must be a workspace member"):
                world.check()

    def test_normalized_shared_library_cycle_rejected(self):
        world = World()
        world.local("CMAEG_Storage", '[dependencies]\ncma_service_auth = { path = "../CMA_SERVICE_AUTH" }', ["CMA_SERVICE_AUTH"])
        world.local("CMA_SERVICE_AUTH", '[dev-dependencies]\ncmaeg_storage = { path = "../CMAEG_Storage" }', ["CMAEG_Storage"])
        self.assertCode(world, "CYCLE", "cmaeg-storage -> cma-service-auth -> cmaeg-storage")
        self.assertCode(world, "TIER")
        self.assertCode(world, "LEAF_PURITY", "cma-service-auth")


if __name__ == "__main__":
    unittest.main()
