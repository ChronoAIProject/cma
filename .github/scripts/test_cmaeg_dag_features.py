"""Synthetic Cargo manifests and explicit lock evidence for DAG v2."""

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, World


class LeafPolicyTests(Assertions):
    def test_exact_ten_leaf_names(self):
        self.assertEqual(dag.LEAVES, {"cmaeg-storage", "cmaeg-whatsapp", "cmaeg-discord",
                                     "cmaeg-lark", "cmaeg-media", "cmaeg-console",
                                     "cmaeg-delivery", "cmaeg-tools",
                                     "cmaeg-telegram", "cmaeg-github"})

    def test_every_leaf_rejects_every_forbidden_name(self):
        banned = ["utoipa", "utoipa-gen", "utoipaFuture", "meteroid-utoipa",
                  "meteroid-utoipa-gen", "meteroid-utoipaFuture", "axum", "reqwest",
                  "hyper", "tower-http", "cma-service-auth", "tokio-tungstenite",
                  "METERoid_UTOIPA"]
        for leaf in sorted(dag.LEAVES):
            for name in banned:
                with self.subTest(leaf=leaf, dependency=name):
                    world = World()
                    world.local(leaf, f'[dependencies]\ninnocent = {{ package = "{name}", version = "1", default-features = false }}', [name])
                    world.package(name)
                    self.assertCode(world, "LEAF_PURITY", dag.canonical_name(name))

    def test_no_optional_leaf_escape_hatch(self):
        for body in ('', '[features]\ndanger = ["dep:hidden"]\n'):
            world = World()
            world.local("cmaeg-tools", body + '[dependencies]\nhidden = { package = "reqwest", version = "1", optional = true, default-features = false }', ["reqwest"])
            world.package("reqwest")
            self.assertCode(world, "LEAF_PURITY")

    def test_cross_platform_and_legacy_sections(self):
        for section in dag.SECTIONS:
            for target in (None, 'cfg(target_os = "windows")', 'cfg(target_os = "linux")', "wasm32-unknown-unknown", "cfg(any())"):
                with self.subTest(section=section, target=target):
                    table = section if target is None else f"target.'{target}'.{section}"
                    world = World()
                    world.local("cmaeg-media", f'[{table}]\nmasked = {{ package = "hyper", version = "1" }}', ["hyper"])
                    world.package("hyper")
                    report = self.assertCode(world, "LEAF_PURITY")
                    self.assertIn(table.replace("'", ""), str(report.diagnostics))

    def test_core_gate_stays_inactive_even_when_lock_contains_utoipa(self):
        for leaf in sorted(dag.LEAVES):
            with self.subTest(leaf=leaf):
                world = World()
                world.core()
                world.local(leaf, '[dependencies]\ncmaeg-core = { path = "../cmaeg-core", default-features = false }', ["cmaeg-core"])
                self.assertPass(world)

    def test_leaf_openapi_request_rejected_even_when_optional_or_nondefault(self):
        for edge, features in (("", ""), (", optional = true", ""),
                               ("", '[features]\nexport = ["domain/openapi"]\n')):
            with self.subTest(edge=edge, features=features):
                world = World()
                world.core()
                requested = '' if features else ', features = ["openapi"]'
                world.local("cmaeg-console", features + '[dependencies]\ndomain = { package = "cmaeg-core", path = "../cmaeg-core", default-features = false' + requested + edge + ' }', ["cmaeg-core"])
                report = self.assertCode(world, "LEAF_PURITY", "meteroid-utoipa")
                witness = next(d for d in report.diagnostics if d.code == "LEAF_PURITY")
                self.assertEqual(len(witness.path), 3)
                self.assertIn("openapi", str(witness.evidence))

    def test_transitive_leaf_paths_report_sibling_and_transport_violations(self):
        world = World()
        world.local("cmaeg-tools", '[dependencies]\ncmaeg-delivery = { path = "../cmaeg-delivery" }', ["cmaeg-delivery"])
        world.local("cmaeg-delivery", '[dependencies]\ncmaeg-media = { path = "../cmaeg-media" }', ["cmaeg-media"])
        world.local("cmaeg-media", '[dependencies]\ntransport = "1"', ["transport"])
        world.package("transport", ["tower-http"])
        world.package("tower-http")
        report = self.assertCode(world, "LEAF_PURITY", "tower-http")
        self.assertEqual({d.path for d in report.diagnostics if d.code == "TIER"}, {
            ("cmaeg-tools", "cmaeg-delivery"),
            ("cmaeg-delivery", "cmaeg-media"),
        })
        diagnostic = next(d for d in report.diagnostics
                          if d.root == "cmaeg-tools" and d.code == "LEAF_PURITY"
                          and d.path[-1].startswith("tower-http "))
        self.assertEqual(len(diagnostic.path), 5)
        self.assertIn("potential locked path", diagnostic.message)

    def test_transitive_strong_forwarding_activates_core_schema(self):
        world = World()
        world.forwarding_core()
        world.local("cmaeg-tools", '''
[dependencies]
cmaeg-core = { path = "../cmaeg-core", features = ["export"], default-features = false }
''', ["cmaeg-core"])
        report = self.assertCode(world, "LEAF_PURITY", "meteroid-utoipa")
        diagnostic = next(d for d in report.diagnostics if d.code == "LEAF_PURITY")
        self.assertEqual(diagnostic.root, "cmaeg-tools")
        self.assertEqual(tuple(p.split()[0] for p in diagnostic.path),
                         ("cmaeg-tools", "cmaeg-core", "meteroid-utoipa"))
        self.assertIn("parent-features=bridge,export,openapi", diagnostic.evidence[-1])

    def test_external_default_features_false_does_not_prune_lock_edges(self):
        world = World()
        world.local("cmaeg-storage", '[dependencies]\ndriver = { version = "1", default-features = false }', ["driver"])
        world.package("driver", ["reqwest"])
        world.package("reqwest")
        self.assertCode(world, "LEAF_PURITY", "potential locked path")

    def test_package_match_exact_for_http_and_prefix_for_schema(self):
        world = World()
        world.local("cmaeg-storage", '[dependencies]\nhyper-util = "1"\naxumish = "1"', ["hyper-util", "axumish"])
        world.package("hyper-util")
        world.package("axumish")
        self.assertPass(world)

    def test_missing_leaf_inventory_is_not_hidden(self):
        world = World()
        world.local("cmaeg-core")
        report = self.assertPass(world)
        self.assertEqual(set(report.missing_leaves), dag.LEAVES)
        self.assertEqual(report.checked_leaves, ())
        self.assertIn("MISSING_LEAVES", str(world.check(require_all_leaves=True).diagnostics))

    def test_all_ten_present_requirement(self):
        world = World()
        for leaf in dag.LEAVES:
            world.local(leaf)
        report = world.check(require_all_leaves=True)
        self.assertTrue(report.ok)
        self.assertEqual(len(report.checked_leaves), 10)
        self.assertEqual(report.missing_leaves, ())

    def test_storage_accepts_migrations_protocol_and_inherited_mongodb(self):
        world = World()
        world.workspace["workspace"]["dependencies"] = {"mongodb": "1"}
        world.local("cma-service-migrations",
                    '[dependencies]\nmongodb = { workspace = true }', ["mongodb"])
        world.local("cma-resource-execution-protocol")
        world.local("cmaeg-storage", '''
[dependencies]
cma-service-migrations = { path = "../cma-service-migrations" }
cma-resource-execution-protocol = { path = "../cma-resource-execution-protocol" }
mongodb = { workspace = true }
''', ["cma-service-migrations", "cma-resource-execution-protocol", "mongodb"])
        world.package("mongodb")
        self.assertPass(world)


class FeatureTests(Assertions):
    def test_base_meteroid_prefix_regression(self):
        world = World()
        world.local("cmaeg-core", '[features]\nopenapi = []\n'
                    '[dependencies]\nu = { package = "meteroid-utoipa", version = "1" }', ["meteroid-utoipa"])
        world.package("meteroid-utoipa")
        self.assertCode(world, "SCHEMA_DECLARATION")
        self.assertCode(world, "SCHEMA_DEFAULT")

    def test_workspace_optional_flag_survives_inheritance(self):
        world = World()
        world.core()
        model = world.model()
        core = model.members["cmaeg-core"]
        edge = model.local[core].dependencies[0]
        self.assertTrue(edge.optional)
        self.assertEqual(edge.destination.name, "meteroid-utoipa")
        self.assertEqual(edge.features, ("axum_extras",))
        self.assertNotIn(edge.destination, model.closure(core).reached)
        self.assertIn(edge.destination, model.closure(core, ("openapi",)).reached)
        self.assertPass(world)

    def test_unconditional_schema_still_banned_with_defaults_false(self):
        for value in (False, True):
            world = World()
            document = world.core()
            document["dependencies"]["utoipa"]["optional"] = False
            document["dependencies"]["utoipa"]["default-features"] = value
            document["features"]["openapi"] = []
            self.assertCode(world, "SCHEMA_DECLARATION")
            self.assertCode(world, "SCHEMA_DEFAULT")

    def test_nested_default_features_activate_optional_schema(self):
        world = World()
        document = world.core()
        document["features"].update(default=["level1"], level1=["level2"], level2=["openapi"])
        self.assertCode(world, "SCHEMA_DEFAULT")

    def test_gate_is_required_for_direct_optional_schema(self):
        for features in ({}, {"schema": ["dep:utoipa"]},
                         {"openapi": [], "schema": ["dep:utoipa"]}):
            world = World()
            world.core()["features"] = features
            self.assertCode(world, "SCHEMA_DECLARATION")

    def test_alternate_feature_cannot_bypass_openapi(self):
        world = World()
        world.core()["features"]["hidden"] = ["dep:utoipa"]
        self.assertCode(world, "SCHEMA_GATE")

    def test_another_feature_may_explicitly_include_openapi(self):
        world = World()
        world.core()["features"]["export"] = ["openapi"]
        self.assertPass(world)

    def test_gate_must_enable_each_schema_declaration_not_just_same_package(self):
        world = World()
        document = world.core()
        document["dependencies"]["second"] = {"package": "meteroid-utoipa", "version": "1", "optional": True}
        document["features"]["export"] = ["openapi", "dep:second"]
        self.assertCode(world, "SCHEMA_DECLARATION", "second")
        document["features"]["openapi"].append("dep:second")
        self.assertPass(world)

    def test_unrelated_default_features_do_not_break_schema_gate(self):
        world = World()
        document = world.core()
        document["features"].update(default=["plain"], plain=[])
        self.assertPass(world)

    def test_implicit_optional_feature_and_dep_suppression(self):
        world = World()
        document = world.core()
        document["features"]["openapi"] = ["utoipa"]
        self.assertCode(world, "SCHEMA_GATE")
        document["features"]["openapi"] = ["dep:utoipa"]
        self.assertPass(world)
        document["features"]["escape"] = ["utoipa"]
        with self.assertRaisesRegex(dag.InputError, "unknown feature"):
            world.check()

    def test_explicit_feature_with_optional_alias_name_remains_valid(self):
        world = World()
        document = world.core()
        document["features"]["utoipa"] = ["openapi"]
        self.assertPass(world)

    def test_core_engine_openapi_forwarding(self):
        world = World()
        world.core()
        world.local("cmaeg-engine", '''
[features]
default = []
openapi = ["dep:utoipa", "cmaeg-core/openapi"]
[dependencies]
cmaeg-core = { path = "../cmaeg-core" }
utoipa = { workspace = true, optional = true }
''', ["cmaeg-core", "meteroid-utoipa"])
        self.assertPass(world)
        model = world.model()
        closure = model.closure(model.members["cmaeg-engine"], ("openapi",))
        self.assertIn("openapi", closure.features[model.members["cmaeg-core"]])

    def test_unrelated_http_root_does_not_unify_leaf_features(self):
        world = World()
        world.core()
        world.local("cmaeg-http", '[dependencies]\ncmaeg-core = { path = "../cmaeg-core", features = ["openapi"] }', ["cmaeg-core"])
        world.local("cmaeg-storage", '[dependencies]\ncmaeg-core = { path = "../cmaeg-core" }', ["cmaeg-core"])
        self.assertPass(world)

    def test_weak_forwarding_waits_for_optional_dependency(self):
        world = World()
        world.core()
        world.local("cmaeg-storage", '''
[features]
default = ["weak"]
weak = ["domain?/openapi"]
later = ["dep:domain"]
[dependencies]
domain = { package = "cmaeg-core", path = "../cmaeg-core", optional = true }
''', ["cmaeg-core"])
        model = world.model()
        root = model.members["cmaeg-storage"]
        self.assertNotIn(model.members["cmaeg-core"], model.closure(root).reached)
        activated = model.closure(root, ("later",))
        self.assertIn("openapi", activated.features[model.members["cmaeg-core"]])
        self.assertCode(world, "LEAF_PURITY")

    def test_strong_forwarding_activates_optional_dependency(self):
        world = World()
        world.core()
        world.local("cmaeg-storage", '''
[features]
default = ["export"]
export = ["domain/openapi"]
[dependencies]
domain = { package = "cmaeg-core", path = "../cmaeg-core", optional = true }
''', ["cmaeg-core"])
        self.assertCode(world, "LEAF_PURITY")

    def test_strong_forwarding_activates_same_named_parent_feature(self):
        world = World()
        world.forwarding_core()
        model = world.model()
        core = model.members["cmaeg-core"]
        closure = model.closure(core, ("export",))
        self.assertEqual(closure.features[core], {"default", "export", "bridge", "openapi"})
        self.assertEqual({p.name for p in closure.reached},
                         {"cmaeg-core", "synthetic-bridge", "meteroid-utoipa"})
        bridge = next(hop for hop in closure.adjacency[core]
                      if hop.dependency.alias == "bridge")
        self.assertIn("requests=default,marker;", bridge.detail)
        self.assertPass(world)

    def test_weak_and_dep_forwarding_do_not_activate_same_named_parent_feature(self):
        for token, requested, live, marker in (
            ("bridge?/marker", ("export",), False, False),
            ("dep:bridge", ("export",), True, False),
            ("bridge?/marker", ("export", "enable"), True, True),
        ):
            with self.subTest(token=token, requested=requested):
                world = World()
                document = world.forwarding_core(token)
                document["features"]["enable"] = ["dep:bridge"]
                model = world.model()
                core = model.members["cmaeg-core"]
                closure = model.closure(core, requested)
                self.assertEqual(closure.features[core], {"default", *requested})
                reached = {p.name for p in closure.reached}
                self.assertNotIn("meteroid-utoipa", reached)
                self.assertEqual("synthetic-bridge" in reached, live)
                if live:
                    bridge = next(hop for hop in closure.adjacency[core]
                                  if hop.dependency.alias == "bridge")
                    self.assertIn("requests=default,marker;" if marker else "requests=default;",
                                  bridge.detail)
                self.assertPass(world)

    def test_strong_forwarding_respects_implicit_feature_suppression(self):
        for suppressed in (False, True):
            with self.subTest(suppressed=suppressed):
                world = World()
                document = world.forwarding_core()
                del document["features"]["bridge"]
                if suppressed:
                    document["features"]["enable"] = ["dep:bridge"]
                model = world.model()
                core = model.members["cmaeg-core"]
                closure = model.closure(core, ("export",))
                expected = {"default", "export"} if suppressed else {"default", "export", "bridge"}
                self.assertEqual(closure.features[core], expected)
                self.assertEqual({p.name for p in closure.reached},
                                 {"cmaeg-core", "synthetic-bridge"})

    def test_nonoptional_forwarding_leaves_same_named_parent_feature_inactive(self):
        world = World()
        document = world.forwarding_core()
        document["dependencies"]["bridge"]["optional"] = False
        document["features"]["bridge"] = ["openapi"]
        model = world.model()
        core = model.members["cmaeg-core"]
        closure = model.closure(core, ("export",))
        self.assertEqual(closure.features[core], {"default", "export"})
        self.assertEqual({p.name for p in closure.reached}, {"cmaeg-core", "synthetic-bridge"})
        bridge = next(hop for hop in closure.adjacency[core]
                      if hop.dependency.alias == "bridge")
        self.assertIn("requests=default,marker;", bridge.detail)
        self.assertPass(world)

    def test_sibling_paths_unify_features_within_one_root(self):
        world = World()
        world.core()
        world.local("cmaeg-engine", '''
[features]
default = []
openapi = ["cmaeg-core/openapi"]
[dependencies]
cmaeg-core = { path = "../cmaeg-core" }
''', ["cmaeg-core"])
        world.local("cmaeg-storage", '[dependencies]\ncmaeg-core = { path = "../cmaeg-core", default-features = false }\ncmaeg-engine = { path = "../cmaeg-engine", features = ["openapi"] }', ["cmaeg-core", "cmaeg-engine"])
        self.assertCode(world, "LEAF_PURITY")
        model = world.model()
        closure = model.closure(model.members["cmaeg-storage"])
        self.assertIn("openapi", closure.features[model.members["cmaeg-core"]])

    def test_weak_combination_cannot_bypass_engine_gate(self):
        world = World()
        world.core()
        world.local("cmaeg-engine", '''
[features]
default = []
openapi = ["domain/openapi"]
weak = ["domain?/openapi"]
enable = ["dep:domain"]
[dependencies]
domain = { package = "cmaeg-core", path = "../cmaeg-core", optional = true }
''', ["cmaeg-core"])
        self.assertCode(world, "SCHEMA_GATE")

    def test_feature_cycles_terminate_and_do_not_hide_dependencies(self):
        world = World()
        document = world.core()
        document["features"].update(default=["a"], a=["b"], b=["a", "openapi"])
        self.assertCode(world, "SCHEMA_DEFAULT")

    def test_build_and_dev_schema_are_not_allowed_gate_locations(self):
        for section in ("build-dependencies", "dev-dependencies", "build_dependencies", "dev_dependencies"):
            world = World()
            document = world.core()
            document[section] = document.pop("dependencies")
            if "dev" in section:
                document[section]["utoipa"]["optional"] = False
                document["features"]["openapi"] = []
            self.assertCode(world, "SCHEMA_DECLARATION")

    def test_other_core_engine_bans_remain_unconditional(self):
        for name, dependency in (("cmaeg-core", "mongodb"), ("cmaeg-engine", "seccompiler")):
            world = World()
            world.local(name, f'[dependencies]\nx = {{ package = "{dependency}", version = "1", optional = true }}', [dependency])
            world.package(dependency)
            self.assertCode(world, "FORBIDDEN")
