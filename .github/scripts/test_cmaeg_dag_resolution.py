"""Synthetic Cargo manifests and explicit lock evidence for DAG v2."""

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, REGISTRY, World


class InheritanceTests(Assertions):
    def make_inherited(self, base, member):
        world = World()
        world.local("cmaeg-storage", '[dependencies]\ncore_alias = { workspace = true }', ["cmaeg-core"])
        world.local("cmaeg-core", '[features]\ndefault = ["base_default"]\nbase_default = []\nfirst = []\nsecond = []')
        world.workspace["workspace"]["dependencies"] = {
            "core_alias": {"package": "cmaeg-core", "path": "crates/cmaeg-core", **base}}
        world.documents["crates/cmaeg-storage/Cargo.toml"]["dependencies"]["core_alias"].update(member)
        return world

    def test_default_feature_inheritance_truth_table(self):
        for base in (None, True, False):
            for member in (None, True, False):
                with self.subTest(base=base, member=member):
                    world = self.make_inherited({} if base is None else {"default-features": base},
                                                {} if member is None else {"default-features": member})
                    model = world.model()
                    root = model.members["cmaeg-storage"]
                    expected = base is not False or member is True
                    self.assertEqual(model.local[root].dependencies[0].default_features, expected)
                    closure = model.closure(root)
                    self.assertEqual("base_default" in closure.features[model.members["cmaeg-core"]], expected)

    def test_member_and_workspace_features_are_additive(self):
        world = self.make_inherited({"features": ["first"], "default-features": False},
                                    {"features": ["second"], "optional": True})
        model = world.model()
        root = model.members["cmaeg-storage"]
        edge = model.local[root].dependencies[0]
        self.assertTrue(edge.optional)
        self.assertEqual(set(edge.features), {"first", "second"})
        self.assertNotIn(model.members["cmaeg-core"], model.closure(root).reached)
        closure = model.closure(root, force_optional=True)
        self.assertEqual(closure.features[model.members["cmaeg-core"]], {"first", "second"})

    def test_legacy_default_features_spelling(self):
        world = self.make_inherited({"default_features": False}, {"default_features": False})
        model = world.model()
        self.assertFalse(model.local[model.members["cmaeg-storage"]].dependencies[0].default_features)

    def test_default_false_keeps_unconditional_dependency(self):
        world = self.make_inherited({"default-features": False}, {"default-features": False})
        model = world.model()
        self.assertIn(model.members["cmaeg-core"], model.closure(model.members["cmaeg-storage"]).reached)

    def test_normalized_workspace_alias_lookup_and_exact_feature_names(self):
        world = self.make_inherited({}, {})
        world.workspace["workspace"]["dependencies"]["core-alias"] = world.workspace["workspace"]["dependencies"].pop("core_alias")
        self.assertPass(world)
        world = World()
        world.core()["features"]["openapi"] = ["dep:UTOIPA"]
        with self.assertRaisesRegex(dag.InputError, "invalid optional dependency feature"):
            world.check()

    def test_source_override_rejected(self):
        world = self.make_inherited({}, {"package": "serde"})
        with self.assertRaisesRegex(dag.InputError, "overrides"):
            world.check()


class LockTests(Assertions):
    def test_versioned_edges_do_not_merge_unrelated_package_versions(self):
        world = World()
        world.local("cmaeg-media", '[dependencies]\nbridge = "1"', ["bridge 1.0.0"])
        world.package("bridge", version="1.0.0")
        world.package("bridge", ["hyper"], version="2.0.0")
        world.package("hyper")
        self.assertPass(world)
        world.lock["package"][0]["dependencies"] = ["bridge 2.0.0"]
        self.assertCode(world, "LEAF_PURITY")

    def test_source_qualified_lock_identity(self):
        world = World()
        other = "git+https://example.invalid/bridge#012345"
        world.local("cmaeg-media", '[dependencies]\nbridge = "1"', [f"bridge 1.0.0 ({REGISTRY})"])
        world.package("bridge")
        world.package("bridge", ["hyper"], source=other)
        world.package("hyper")
        self.assertPass(world)
        world.lock["package"][0]["dependencies"] = [f"bridge 1.0.0 ({other})"]
        world.documents["crates/cmaeg-media/Cargo.toml"]["dependencies"]["bridge"] = {"git": "https://example.invalid/bridge"}
        self.assertCode(world, "LEAF_PURITY")

    def test_git_selector_mismatch_cannot_choose_safe_lock_graph(self):
        for selector in ("branch", "tag", "rev"):
            with self.subTest(selector=selector):
                world = World()
                document = world.local("cmaeg-media", f'[dependencies]\nbridge = {{ git = "https://example.invalid/bridge", {selector} = "danger" }}', ["bridge"])
                world.package("bridge", source=f"git+https://example.invalid/bridge?{selector}=safe#012345")
                with self.assertRaisesRegex(dag.InputError, "selector mismatch"):
                    world.check()
                document["dependencies"]["bridge"][selector] = "safe"
                self.assertPass(world)

    def test_registry_dependency_cannot_bind_a_git_identity(self):
        world = World()
        world.local("cmaeg-media", '[dependencies]\nbridge = "1"', ["bridge"])
        world.package("bridge", source="git+https://example.invalid/bridge#012345")
        with self.assertRaisesRegex(dag.InputError, "registry lock source"):
            world.check()

    def test_named_registry_requires_configuration_evidence(self):
        world = World()
        world.local("cmaeg-media", '[dependencies]\nbridge = { version = "1", registry = "private" }', ["bridge"])
        world.package("bridge")
        with self.assertRaisesRegex(dag.InputError, "named registry"):
            world.check()

    def test_version_only_dependency_cannot_use_local_manifest_pruning(self):
        world = World()
        world.core()
        world.local("cmaeg-storage", '[dependencies]\ndomain = { package = "cmaeg-core", version = "0.1" }', ["cmaeg-core"])
        with self.assertRaisesRegex(dag.InputError, "registry lock source"):
            world.check()

    def test_external_duplicate_name_cannot_evade_internal_tier_rule(self):
        world = World()
        world.local("cma-service-migrations")
        world.package("cma-service-migrations")
        world.local("cmaeg-core", '[dependencies]\ncma-service-migrations = "1"', ["cma-service-migrations 1.0.0"])
        with self.assertRaisesRegex(dag.InputError, "does not point to workspace member"):
            world.check()

    def test_ambiguous_unqualified_lock_reference_rejected(self):
        world = World()
        world.local("cmaeg-media", '[dependencies]\nx = "1"', ["x"])
        world.package("x")
        world.package("x", version="2.0.0")
        with self.assertRaisesRegex(dag.InputError, "ambiguous lock"):
            world.check()

    def test_ambiguous_manifest_binding_rejected(self):
        world = World()
        world.local("cmaeg-media", '[dependencies]\nx = "1"', ["x 1.0.0", "x 2.0.0"])
        world.package("x")
        world.package("x", version="2.0.0")
        with self.assertRaisesRegex(dag.InputError, "ambiguous manifest"):
            world.check()

    def test_missing_external_lock_record_rejected(self):
        world = World()
        world.local("cmaeg-storage", '[dependencies]\nreqwest = "1"')
        with self.assertRaisesRegex(dag.InputError, "unresolved or ambiguous manifest"):
            world.check()

    def test_missing_local_record_rejected(self):
        world = World()
        world.local("cmaeg-core")
        world.lock["package"][0]["name"] = "other"
        with self.assertRaisesRegex(dag.InputError, "missing local lock"):
            world.check()

    def test_unknown_external_to_local_feature_request_fails_closed(self):
        world = World()
        world.core()
        world.local("cmaeg-media", '[dependencies]\nbridge = "1"', ["bridge"])
        world.package("bridge", ["cmaeg-core"])
        with self.assertRaisesRegex(dag.InputError, "external-to-local"):
            world.check()

    def test_lock_cycles_terminate_and_find_forbidden_package(self):
        world = World()
        world.local("cmaeg-media", '[dependencies]\na = "1"', ["a"])
        world.package("a", ["b"])
        world.package("b", ["a", "hyper"])
        world.package("hyper")
        self.assertCode(world, "LEAF_PURITY")

    def test_unreachable_global_lock_bans_are_not_failures(self):
        world = World()
        world.local("cmaeg-media")
        world.package("reqwest", ["hyper"])
        world.package("hyper")
        self.assertPass(world)
