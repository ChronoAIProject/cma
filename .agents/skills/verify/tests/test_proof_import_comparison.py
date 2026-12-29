"""Check proof import selection and review without invoking compilers."""

from contextlib import nullcontext
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import cargo_inputs
from refusals import Refusal
from review import Review
from scope import select


def member(root, name, dependency=None):
    directory = root / "api/crates" / name
    return {"id": f"{root}:{name}", "name": name, "manifest_path": str(directory / "Cargo.toml"),
            "targets": [{"name": name, "crate_types": ["rlib"], "kind": ["lib"],
                         "src_path": str(directory / "src/lib.rs")}],
            "dependencies": [{"name": dependency, "path": str(directory.parent / dependency)}]
                            if dependency else []}


def declaration(caller, alias, producer, features=()):
    return {"caller": caller, "caller_kind": "lib", "alias": alias, "package": producer,
            "version": "0.1.0", "library": producer, "crate_types": ["rlib"], "features": list(features)}


def register(package, *entries):
    path = Path(package["manifest_path"]).parent / "formal/imports.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"schema": 1, "imports": entries}))


def metadata(root, packages):
    aliases = {"consumer": "renamed", "sink": "bridge", "ordinary": "ordinary_dep"}
    nodes = []
    for name, package in packages.items():
        deps = [{"name": aliases[name], "pkg": packages[dep["name"]]["id"],
                 "dep_kinds": [{"kind": None}]}
                for dep in package["dependencies"]]
        nodes.append({"id": package["id"], "deps": deps})
    return {"workspace_members": [package["id"] for package in packages.values()],
            "workspace_root": str(root / "api"), "resolve": {"nodes": nodes}}


class ProofImportComparison(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name).resolve()
        self.current, self.previous = root / "current", root / "previous"
        members = {"producer": None, "consumer": "producer", "sink": "consumer",
                   "ordinary": "producer", "other": None}
        self.packages, self.old_packages = (
            {name: member(tree, name, dependency) for name, dependency in members.items()}
            for tree in (self.current, self.previous))

    def test_normal_comparison_follows_both_sides_transitively_and_keeps_product_selection(self):
        registered = "api/crates/consumer/formal/imports.json"
        register(self.old_packages["consumer"], declaration("consumer", "renamed", "producer"))
        register(self.packages["sink"], declaration("sink", "bridge", "consumer"))
        checkout = SimpleNamespace(root=self.current, revision=lambda _: "head",
                                   git=lambda *args, **kwargs: SimpleNamespace(stdout=registered + "\0"))
        changed = {"api/crates/producer/src/spec.rs"}
        inputs = {"shared_paths": [], "test_programs": [], "image_packages": {}}
        with (
            patch("scope.changed", return_value=(changed, False)),
            patch("scope.product_inputs", return_value=inputs),
            patch("scope.literal_reads", return_value=set()),
            patch("scope.snapshot", return_value=nullcontext(self.previous)),
            patch("scope.previous_packages", return_value=self.old_packages),
            patch("cargo_inputs.locked_workspace", side_effect=[
                (metadata(self.current, self.packages), "host", "host"),
                (metadata(self.previous, self.old_packages), "host", "host"),
            ]),
        ):
            result = select(checkout, self.packages, "base", [], "comparison")
        self.assertFalse(result.full)
        self.assertEqual(result.crates, ["producer"])
        self.assertEqual(result.proof_crates, ["producer", "consumer", "sink"])
        self.assertEqual(result.affected, ["consumer", "ordinary", "producer", "sink"])

    def test_conflicting_declaration_cannot_hide_the_locked_alias(self):
        register(self.packages["consumer"], declaration("consumer", "renamed", "other"))
        with patch("cargo_inputs.locked_workspace", return_value=(metadata(self.current, self.packages), "host", "host")):
            edges = set(cargo_inputs.import_edges(self.packages, self.current / "api", self.current / "api"))
        self.assertEqual(edges, {("producer", "consumer"), ("other", "consumer")})

    def test_invalid_declaration_keeps_the_existing_refusal(self):
        entry = declaration("consumer", "renamed", "producer")
        register(self.packages["consumer"], entry, entry)
        with self.assertRaisesRegex(Refusal, "duplicate dependency alias") as error:
            list(cargo_inputs.import_edges(self.packages, self.current / "api", self.current / "api"))
        self.assertEqual(error.exception.code, "INPUT-FORMAT")

    def test_review_preserves_complete_old_and_new_declarations(self):
        before, after = self.old_packages["consumer"], self.packages["consumer"]
        removed = declaration("consumer", "removed", "producer")
        added = declaration("consumer", "added", "producer")
        changed = declaration("consumer", "renamed", "producer", ["frost"])
        updated = dict(changed, features=["frost", "lit"], version="0.2.0")
        unchanged = declaration("consumer", "same", "producer", ["lit", "frost"])
        register(before, unchanged, changed, removed)
        register(after, updated, added, dict(unchanged, features=["frost", "lit"]))
        review = Review()
        review.imports("consumer", before, after, self.previous, self.current)
        expected = [(None, added), (removed, None), (changed, updated)]
        self.assertEqual(review.entries, [
            {"code": "RULE-CHANGED", "crate": "consumer", "function": "", "kind": "proof import",
             "old": old, "new": new, "file": "api/crates/consumer/formal/imports.json", "line": 1}
            for old, new in expected
        ])
