"""Synthetic Cargo manifests and explicit lock evidence for DAG v2."""

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, World


class StructuralTests(Assertions):
    def test_storage_auth_is_removed_from_allowlist(self):
        self.assertNotIn("cma-service-auth", dag.ALLOW["cmaeg-storage"])
        world = World()
        world.local("cmaeg-storage", '[dependencies]\nauth = { package = "cma-service-auth", path = "../cma-service-auth", optional = true }', ["cma-service-auth"])
        world.local("cma-service-auth")
        self.assertCode(world, "TIER")
        self.assertCode(world, "LEAF_PURITY")

    def test_optional_upward_edge_and_cycle_rejected(self):
        world = World()
        world.local("cmaeg-core", '[dependencies]\ncmaeg-engine = { path = "../cmaeg-engine", optional = true }', ["cmaeg-engine"])
        world.local("cmaeg-engine", '[dependencies]\ncmaeg-core = { path = "../cmaeg-core" }', ["cmaeg-core"])
        self.assertCode(world, "TIER")
        self.assertCode(world, "CYCLE")

    def test_exact_self_dev_exception_and_feature_activation(self):
        world = World()
        world.core()
        document = world.local("cmaeg-storage", '''
[features]
test-support = ["domain/openapi"]
[dependencies]
domain = { package = "cmaeg-core", path = "../cmaeg-core" }
[dev-dependencies]
myself = { package = "cmaeg-storage", path = ".", features = ["test-support"] }
''', ["cmaeg-core"])
        report = self.assertCode(world, "LEAF_PURITY")
        self.assertNotIn("CYCLE", str(report.diagnostics))
        self.assertNotIn("TIER", str(report.diagnostics))
        document["dev-dependencies"]["myself"]["path"] = "./"
        self.assertCode(world, "CYCLE")
        self.assertCode(world, "TIER")

    def test_self_dev_exception_is_not_extended_to_other_scopes(self):
        for section in ("dependencies", "build-dependencies", "dev_dependencies", "target.'cfg(windows)'.dev-dependencies"):
            with self.subTest(section=section):
                world = World()
                world.local("cmaeg", f'[{section}]\ncmaeg = {{ path = "." }}')
                self.assertCode(world, "CYCLE")

    def test_shared_library_cycles_remain_visible(self):
        world = World()
        world.local("cmaeg", '[dependencies]\ncma-service-auth = { path = "../cma-service-auth" }', ["cma-service-auth"])
        world.local("cma-service-auth", '[dev-dependencies]\ncmaeg = { path = "../cmaeg" }', ["cmaeg"])
        self.assertCode(world, "CYCLE", "cma-service-auth")

    def test_unknown_cmaeg_package_rejected(self):
        world = World()
        world.local("cmaeg-brand-new")
        self.assertCode(world, "UNREGISTERED")

    def test_external_cmaeg_package_not_a_member(self):
        world = World()
        world.local("cmaeg", '[dependencies]\ncmaeg-core = "1"', ["cmaeg-core"])
        world.package("cmaeg-core")
        self.assertCode(world, "MEMBERSHIP")

    def test_workspace_globs_exclusions_and_root_package(self):
        world = World()
        world.local("cmaeg-core")
        world.local("cmaeg-unknown")
        world.workspace["workspace"].update(members=["crates/*"], exclude=["crates/cmaeg-unknown"])
        self.assertPass(world)
        world.workspace["package"] = {"name": "cmaeg", "version": "0.1.0"}
        world.package("cmaeg", version="0.1.0", source=None)
        self.assertIn("cmaeg", self.assertPass(world).members)
