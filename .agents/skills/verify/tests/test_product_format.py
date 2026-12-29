"""The product phase also checks changed Rust files used by proofs."""

from contextlib import nullcontext
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import pipeline
import product
import proof_pipeline
from refusals import Refusal
from scope import Selection, select
from tool_pins import RUST


class ProductFormat(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.outer = "api/components/rain garden"
        self.inner = f"{self.outer}/planting station"
        self.client = f"{self.outer}/formal/client/observations/first bloom.rs"
        self.spec = f"{self.inner}/kernel/season_spec.rs"
        self.binary = f"{self.outer}/entry/runner_spec.rs"
        self.checkout = Mock(root=self.root)
        self.checkout.metadata.return_value = {
            "rain-garden": self.package(self.outer, "2021", ("entry/facade.rs", "lib", "2024"),
                                        ("entry/runner_spec.rs", "bin", "2021")),
            "planting-station": self.package(self.inner, "2018", ("kernel/index.rs", "lib", "2018")),
        }
        self.checkout.cargo.return_value = self.checkout.command.return_value = SimpleNamespace(returncode=0)

    def package(self, root, edition, *targets):
        return {"manifest_path": str(self.root / root / "Cargo.toml"), "edition": edition, "dependencies": [],
                "targets": [{"src_path": str(self.root / root / path), "kind": [kind],
                             "crate_types": [kind], "edition": target_edition}
                            for path, kind, target_edition in targets]}

    def write(self, name):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("// synthetic input\n", encoding="utf-8")
        return path

    def selection(self, *paths):
        return Selection("base", "head", list(paths), ["rain-garden"], ["rain-garden"], [], False, "fixture")

    def test_product_checks_owned_proof_sources_with_their_target_editions(self):
        unrelated = (f"{self.outer}/formal/client/notes.md", f"{self.outer}/tests/formal/client/sample.rs",
                     f"{self.outer}/entry/test_data.rs", "api/unowned/cloud_spec.rs")
        for name in (self.client, self.spec, self.binary, *unrelated):
            self.write(name)
        deleted = f"{self.inner}/formal/client/removed.rs"
        evidence = product.run(self.checkout, self.selection(self.spec, self.client, self.binary, deleted, *unrelated))
        self.checkout.metadata.assert_called_once_with()
        commands = [call.args[0] for call in self.checkout.command.call_args_list]
        self.assertEqual(commands, [
            ["rustfmt", "+" + RUST["workspace"], "--check", "--edition", edition,
             "--config", "skip_children=true", "--", path]
            for path, edition in ((self.binary, "2021"), (self.client, "2024"), (self.spec, "2018"))
        ])
        self.assertEqual(evidence["commands"][:5], [
            {"command": command, "status": "passed"}
            for command in (["cargo", "fmt", "--all", "--check"], *commands,
                            ["cargo", "check", "--locked", "-p", "rain-garden", "--all-targets", "--all-features"])
        ])

    def test_refuses_a_format_difference_before_running_cargo_checks(self):
        self.write(self.client)
        self.checkout.command.return_value = SimpleNamespace(returncode=1)
        with self.assertRaises(Refusal) as error:
            product.run(self.checkout, self.selection(self.client))
        self.assertEqual(error.exception.code, "CHECK-FAILED")
        self.assertIn(self.client, str(error.exception))
        self.checkout.cargo.assert_called_once_with("fmt", "--all", "--check", timeout=900, check=False)

    def test_refuses_a_symlink_in_place_of_a_proof_file(self):
        path = self.write(self.spec)
        path.unlink()
        path.symlink_to(self.root / "missing.rs")
        with self.assertRaisesRegex(Refusal, "Expected a regular proof source file"):
            product.run(self.checkout, self.selection(self.spec))
        self.checkout.command.assert_not_called()

    def test_refuses_a_detached_spec_with_ambiguous_target_editions(self):
        ambiguous = f"{self.outer}/entry/fitness_spec.rs"
        self.write(ambiguous)
        with self.assertRaisesRegex(Refusal, "Cannot select a proof edition") as error:
            product.run(self.checkout, self.selection(ambiguous))
        self.assertEqual(error.exception.code, "INPUT-FORMAT")
        self.assertIn(ambiguous, str(error.exception))
        self.checkout.command.assert_not_called()

    def test_push_and_acceptance_use_tracked_proofs_with_the_planned_scope(self):
        for name in (self.client, self.spec):
            self.write(name)
        generated = f"{self.outer}/target/debug/generated_spec.rs"
        self.write(generated)
        self.checkout.revision.return_value = "head"
        self.checkout.git.return_value = SimpleNamespace(stdout=f"{self.client}\0{self.spec}\0")
        packages = self.checkout.metadata.return_value
        inputs = {"test_programs": [], "image_packages": {}}
        cases = [("acceptance", None, ["rain-garden"], [], [self.client]),
                 ("acceptance", "base", ["rain-garden"], [self.spec], [self.client, self.spec]),
                 ("push", "base", [], [], [self.client, self.spec]),
                 ("comparison", "base", [], [], [])]
        with (patch("scope.product_inputs", return_value=inputs),
              patch("scope.integration_targets", return_value=({}, {})),
              patch("scope.changed") as changed,
              patch.object(product, "selection_index", return_value=nullcontext({}))):
            for mode, base, names, paths, expected in cases:
                with self.subTest(mode=mode, base=base):
                    changed.return_value = set(paths), True
                    self.checkout.git.reset_mock()
                    selection = select(self.checkout, packages, base, names, mode)
                    self.assertEqual(selection.paths, paths)
                    self.assertTrue(selection.full)
                    evidence = product.run(self.checkout, selection, packages=packages, mode=mode)
                    self.assertEqual([row["command"][-1] for row in evidence["commands"]
                                      if row["command"][0] == "rustfmt"], expected)
                    if mode == "comparison":
                        self.checkout.git.assert_not_called()
                    else:
                        self.checkout.git.assert_called_once_with("ls-files", "--cached", "-z", "--", "api", env={})
        self.checkout.metadata.assert_not_called()

    def test_missing_tracked_proof_is_distinct_from_a_staged_deletion(self):
        packages = self.checkout.metadata.return_value
        with patch.object(product, "selection_index", return_value=nullcontext({})):
            for mode in ("push", "acceptance"):
                with self.subTest(mode=mode):
                    self.checkout.git.return_value = SimpleNamespace(stdout=self.client + "\0")
                    with self.assertRaises(Refusal) as error:
                        product.run(self.checkout, self.selection(), packages=packages, mode=mode)
                    self.assertEqual(error.exception.code, "INPUT-MISSING")
                    self.assertIn(self.client, str(error.exception))
                    self.checkout.git.return_value = SimpleNamespace(stdout="")
                    product.run(self.checkout, self.selection(self.client), packages=packages, mode=mode)
                    self.checkout.command.assert_not_called()

    def test_full_compatibility_check_formats_all_named_packages_without_a_base(self):
        for name in (self.client, self.spec):
            self.write(name)
        packages = self.checkout.metadata.return_value
        packages["rain-garden"]["dependencies"] = [
            {"name": "planting-station", "path": str(self.root / self.inner)}]
        for package in packages.values():
            directory = Path(package["manifest_path"]).parent.relative_to(self.root)
            self.write(f"{directory}/formal/coverage.tsv")
        packages["adviser"] = self.package("api/adviser", "2021", ("lib.rs", "lib", "2021"))
        packages["adviser"]["dependencies"] = [
            {"name": "planting-station", "path": str(self.root / self.inner), "kind": "dev"}]
        packages["orchard"] = self.package("api/orchard", "2021", ("src/lib.rs", "lib", "2021"))
        self.checkout.git.return_value = SimpleNamespace(stdout=f"{self.client}\0{self.spec}\0")
        inputs = {"test_programs": [], "image_packages": {}}
        names = ["rain-garden", "planting-station"]
        for requested in (names, names[::-1], names + names, []):
            with (self.subTest(requested=requested),
                  patch("scope.product_inputs", return_value=inputs),
                  patch("scope.integration_targets", return_value=({}, {})),
                  patch.object(proof_pipeline, "Session") as session,
                  patch.object(product, "selection_index", return_value=nullcontext({}))):
                args = SimpleNamespace(crate=requested, logic=None, write=False,
                                       quick=False, drift=False, audit_only=False)
                self.checkout.reset_mock()
                session.return_value.run.return_value = {"crates": {}}
                proof_pipeline.compatibility_check(self.checkout, args)
                session.return_value.run.assert_called_once_with("proofs", quick=False, logic=None)
                selected = session.call_args.args[2]
                self.assertEqual(selected.crates, sorted(names))
                self.assertEqual(selected.affected, sorted(names + ["adviser"]))
                formatted = [call.args[0][-1] for call in self.checkout.command.call_args_list]
                self.assertEqual(formatted, [self.client, self.spec])
                commands = [call.args for call in self.checkout.cargo.call_args_list]
                self.assertEqual([cmd[0] for cmd in commands], ["fmt", "check", "build", "clippy", "nextest", "test"])
                for command in commands[1:]:
                    actual = [command[i + 1] for i, arg in enumerate(command) if arg == "-p"]
                    self.assertEqual(actual, selected.affected)
                session.return_value.close.assert_called_once_with()

    def test_pipeline_passes_the_resolved_packages_and_mode_to_product(self):
        selection = self.selection(self.client)
        packages = self.checkout.metadata.return_value
        args = SimpleNamespace(phase="product", write=False)
        for mode in ("comparison", "push", "acceptance"):
            with self.subTest(mode=mode), patch.object(product, "run", return_value={}) as run:
                result = {"mode": mode, "phases": [{"id": "product", "required": True}], "refusals": [], "review": []}
                self.assertEqual(pipeline.run(self.checkout, args, result, packages, selection), 0)
                run.assert_called_once_with(self.checkout, selection, packages=packages, mode=mode)
