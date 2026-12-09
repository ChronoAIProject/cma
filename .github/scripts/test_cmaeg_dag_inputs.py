"""Malformed or unsupported Cargo evidence fails before policy evaluation."""

import copy

import check_cmaeg_dag as dag
from check_cmaeg_dag_test_support import Assertions, World


class InvalidInputTests(Assertions):
    def test_bad_values_fail_closed(self):
        cases = [
            ('[dependencies]\nx = 4', "dependency must"),
            ('[dependencies]\nx = { version = "1", optional = "false" }', "optional must"),
            ('[dependencies]\nx = { version = "1", default-features = 0 }', "default-features must"),
            ('[dependencies]\nx = { version = "1", features = "x" }', "features must"),
            ('[dependencies]\nx = { path = 0 }', "invalid dependency path"),
            ('[dependencies]\nx = { version = "1", default-features = true, default_features = false }', "duplicate default"),
            ('[features]\na = ["missing"]', "unknown feature"),
            ('[features]\na = ["dep:missing"]', "invalid optional"),
            ('[features]\na = ["missing?/x"]', "invalid dependency feature"),
            ('[features]\na = "x"', "array"),
            ('[target]\nwindows = 1', "must be a table"),
            ('[dev-dependencies]\nx = { version = "1", optional = true }', "cannot be optional"),
        ]
        for body, message in cases:
            with self.subTest(body=body):
                world = World()
                world.local("cmaeg-media", body, ["x"])
                world.package("x")
                with self.assertRaisesRegex(dag.InputError, message):
                    world.check()

    def test_duplicate_normalized_aliases_and_packages(self):
        world = World()
        world.local("cmaeg-core")
        world.workspace["workspace"]["dependencies"] = {"safe_name": "1", "SAFE-NAME": "1"}
        with self.assertRaisesRegex(dag.InputError, "duplicate normalized workspace"):
            world.check()
        world = World()
        world.local("cmaeg-core")
        world.local("CMAEG_Core")
        with self.assertRaisesRegex(dag.InputError, "duplicate lock identity"):
            world.check()

    def test_renamed_path_must_match_actual_package(self):
        world = World()
        world.local("cmaeg-core")
        world.local("cmaeg-storage", '[dependencies]\ninnocent = { path = "../cmaeg-core" }', ["cmaeg-core"])
        with self.assertRaisesRegex(dag.InputError, "path contains"):
            world.check()

    def test_path_escape_and_missing_member_fail_closed(self):
        world = World()
        world.local("cmaeg-core")
        world.workspace["workspace"]["members"].append("crates/missing")
        with self.assertRaisesRegex(dag.InputError, "member does not exist"):
            world.check()
        world.workspace["workspace"]["members"] = ["../outside"]
        with self.assertRaisesRegex(dag.InputError, "escapes"):
            world.check()

    def test_unsupported_patch_resolution_fails_closed(self):
        world = World()
        world.local("cmaeg-core")
        world.workspace["patch"] = {"crates-io": {"x": {"path": "x"}}}
        with self.assertRaisesRegex(dag.InputError, "unsupported"):
            world.check()

    def test_inherited_version_requires_literal_boolean(self):
        world = World()
        world.local("cmaeg-core")["package"]["version"] = {"workspace": 1}
        with self.assertRaisesRegex(dag.InputError, "invalid inherited package.version"):
            world.check()

    def test_lock_malformed_duplicate_and_missing_references(self):
        for mutate in (lambda w: w.lock.update(version=99),
                       lambda w: w.lock["package"].append(copy.deepcopy(w.lock["package"][0])),
                       lambda w: w.lock["package"][0].update(dependencies=["missing"]),
                       lambda w: w.lock["package"][0].update(dependencies=["bad lock reference extra"])):
            world = World()
            world.local("cmaeg-core")
            mutate(world)
            with self.assertRaises(dag.InputError):
                world.check()
