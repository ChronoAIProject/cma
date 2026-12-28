"""Check cross-package path selection for a test-only suite and product crates."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from context import Checkout
from refusals import Refusal
from scope import Graph, literal_reads, select


class IntegrationScope(unittest.TestCase):
    suite = "api/tests/integration"
    source = "api/crates/library/src"
    product = "api/crates/application/src"
    plain = "// fixture without a cross-package path\n"
    inputs = {"shared_paths": [], "test_programs": [], "image_packages": {}}

    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.checkout = Checkout(self.root / ".agents/skills/verify")
        self.checkout.git("init", "-q")
        self.extra_packages = {}
        self.docs = self.suite + "/README.md"
        self.target = self.suite + "/services.rs"
        self.product_docs = "api/crates/application/README.md"
        self.reader = self.product + "/lib.rs"
        self.fixture = self.source + "/two words.rs"
        self.suite_fixture = self.suite + "/helpers/two words.rs"
        self.other = "api/crates/unrelated/src/lib.rs"
        self.write("api/Cargo.toml", "[workspace]\n")
        self.write(self.suite + "/Cargo.toml", '[package]\nname = "suite"\n')
        self.write(self.suite + "/checks/checks.json", "{}\n")
        self.write(self.suite + "/models/lease/cases.json", "{}\n")
        self.write(self.suite + "/models/lease/README.md", f"See `{self.other}`.\n")
        for name in (self.docs, self.target, self.product_docs, self.reader,
                     self.fixture, self.suite_fixture, self.other):
            self.write(name, self.plain)
        data = "api/formal"
        self.write(data + "/product-inputs.json", json.dumps(self.inputs))
        self.write(data + "/accepted.tsv", "crate\tboundary-test\tproved\tmodels\n")
        self.base = self.commit(
            "api/Cargo.toml", self.suite + "/Cargo.toml", self.suite + "/checks/checks.json",
            self.suite + "/models/lease/cases.json", self.suite + "/models/lease/README.md",
            self.docs, self.target, self.product_docs, self.reader, self.fixture, self.suite_fixture,
            self.other, data + "/product-inputs.json", data + "/accepted.tsv",
        )
        self.packages = self.metadata(self.root)
        self.graph = Graph(self.checkout, self.packages, self.inputs)
        self.enterContext(patch.object(Checkout, "cargo", side_effect=self.base_metadata))

    def write(self, file, contents):
        path = self.root / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents, encoding="utf-8")

    def commit(self, *paths):
        self.checkout.git("add", "--", *paths)
        self.checkout.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                          "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                          "commit", "-q", "-s", "-m", "Fixture inputs")
        return self.checkout.revision("HEAD")

    def metadata(self, root):
        directories = {"library": "api/crates/library", "application": "api/crates/application",
                       "unrelated": "api/crates/unrelated", "suite": self.suite, **self.extra_packages}
        packages = {
            name: {
                "name": name, "id": name, "manifest_path": str(root / directory / "Cargo.toml"),
                "targets": [], "dependencies": [],
            }
            for name, directory in directories.items()
        }
        packages["suite"].update(
            publish=[], features={},
            metadata={"cma": {"side": "integration", "layer": "integration", "role": "test"}},
            targets=[{"kind": ["test"], "crate_types": ["bin"], "test": True,
                      "name": "services", "src_path": str(root / self.target)}],
            dependencies=[{"name": "application", "path": str(root / self.product).removesuffix("/src"),
                           "kind": "dev", "rename": "app"}],
        )
        return packages

    def base_metadata(self, *args, **kwargs):
        *command, manifest = args
        self.assertEqual(command, ["metadata", "--locked", "--no-deps", "--format-version", "1",
                                   "--manifest-path"])
        self.assertTrue(kwargs["capture"])
        packages = self.metadata(manifest.parents[1])
        return SimpleNamespace(stdout=json.dumps({"packages": list(packages.values()),
                                                   "workspace_members": list(packages)}))

    def selection(self, base=None):
        return select(self.checkout, self.packages, base or self.base, [], "comparison")

    def test_suite_target_paths_in_base_head_and_working_tree(self):
        for text, expected in (
            ('use std::fs::{read_dir as r#entries}; fn f() { let _ = entries(\n'
             '    concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/library", "/src")); }',
             self.source),
            ('use std::fs::read as raw; '
             'fn f() { let _ = raw(r#"../../crates/library/src/two words.rs"#); }',
             self.fixture),
            ('const F: &str = include_str!("../../crates/library/src/two words.rs");',
             self.fixture),
        ):
            with self.subTest(text=text):
                self.write(self.target, text + "\n")
                base = self.commit(self.target)
                for ref in (base, "HEAD", None):
                    self.assertIn(expected, literal_reads(self.checkout, ref, self.graph))
                self.write(self.fixture, "// changed shared input\n")
                selected = self.selection(base)
                self.assertEqual(selected.paths, [self.fixture])
                self.assertTrue(selected.full)
                self.assertEqual(selected.affected, sorted(self.packages))
                self.assertEqual(selected.base_integration_suites["suite"].targets, ("services",))
                self.assertEqual(selected.proof_crates, ["application", "library", "unrelated"])
                self.write(self.fixture, self.plain)

    def test_retains_suite_reader_from_base_head_or_working_tree(self):
        read = 'const F: &str = include_str!("../../crates/library/src/two words.rs");\n'
        self.write(self.target, read)
        base = self.commit(self.target)
        self.write(self.target, self.plain)
        without_reader = self.commit(self.target)
        self.write(self.fixture, "// changed shared input\n")
        self.assertIn(self.fixture, literal_reads(self.checkout, base, self.graph))
        self.assertNotIn(self.fixture, literal_reads(self.checkout, "HEAD", self.graph))
        self.assertTrue(self.selection(base).full)
        self.assertFalse(self.selection().full)
        self.write(self.target, read)
        self.commit(self.target)
        self.write(self.target, self.plain)
        self.assertIn(self.fixture, literal_reads(self.checkout, "HEAD", self.graph))
        self.assertNotIn(self.fixture, literal_reads(self.checkout, None, self.graph))
        selected = self.selection(without_reader)
        self.assertEqual(selected.paths, [self.fixture])
        self.assertTrue(selected.full)
        self.commit(self.target)
        self.write(self.target, read)
        self.assertNotIn(self.fixture, literal_reads(self.checkout, "HEAD", self.graph))
        self.assertIn(self.fixture, literal_reads(self.checkout, None, self.graph, readers={self.target}))
        self.assertTrue(self.selection().full)

    def test_markdown_in_suite_and_product_reads_the_complete_path(self):
        for reader, fixture in ((self.docs, self.fixture), (self.product_docs, self.fixture),
                                (self.product_docs, self.suite_fixture)):
            with self.subTest(reader=reader, fixture=fixture):
                self.write(reader, f"Use `{fixture}` for the fixture.\n")
                base = self.commit(reader)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, self.graph), {fixture})
                if fixture == self.fixture:
                    self.write(fixture, "// changed shared input\n")
                    selected = self.selection(base)
                    self.assertEqual(selected.paths, [fixture])
                    self.assertTrue(selected.full)
                    self.write(fixture, self.plain)
                self.write(reader, self.plain)
                self.commit(reader)

    def test_product_raw_read_can_reference_suite_owned_input(self):
        for text in (
            f'fn f() {{ let _ = std::fs::read(r#"{self.suite_fixture}"#); }}',
            f'// See `{self.suite_fixture}`.',
        ):
            with self.subTest(text=text):
                self.write(self.reader, text + "\n")
                base = self.commit(self.reader)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, self.graph), {self.suite_fixture})
                self.write(self.other, "// unrelated input\n")
                self.assertEqual(self.selection(base).affected, ["unrelated"])
                self.write(self.other, self.plain)

    def test_directory_read_keeps_the_workspace_suite_prefix(self):
        directory = self.suite + "/helpers"
        self.write(self.reader, f'fn files() {{ let _ = std::fs::read_dir("{directory}"); }}\n')
        base = self.commit(self.reader)
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, self.graph), {directory})
        self.write(self.other, "// unrelated input\n")
        self.assertEqual(self.selection(base).affected, ["unrelated"])

    def test_markdown_preserves_quoted_paths_and_longer_code_span_delimiters(self):
        for reader, target, reference in (
            (self.product_docs, self.source + "/read, write.rs", '"/export path/repo/{target}"'),
            (self.product_docs, self.source + "/one` two.rs", '"/export path/repo/{target}"'),
            (self.product_docs, self.source + "/two words.rs", '`cat "{target}"`'),
            (self.docs, self.source + "/one` two.rs", "`` {target} ``"),
        ):
            with self.subTest(reader=reader):
                self.write(target, self.plain)
                self.write(reader, "Read " + reference.format(target=target) + " for the fixture.\n")
                base = self.commit(reader, target)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, self.graph), {target})
                self.write(target, "// changed shared input\n")
                self.assertTrue(self.selection(base).full)
                self.write(target, self.plain)
                self.write(reader, self.plain)
                self.commit(reader)

    def test_markdown_distinguishes_prose_escapes_from_literal_backslashes(self):
        quoted = self.source + r'/read\notes "safe".rs'
        literal = self.source + r'/read\notes \"safe\".rs'
        self.write(quoted, self.plain)
        self.write(literal, self.plain)
        for reference, target in (
            (f'"{literal}"', quoted),
            (f"'{literal}'", literal),
            (f"`` {literal} ``", literal),
            (f'`cat "{literal}"`', quoted),
        ):
            with self.subTest(reference=reference):
                self.write(self.docs, f"Read {reference} for the fixture.\n")
                base = self.commit(self.docs, quoted, literal)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, self.graph), {target})
                self.write(target, "// changed shared input\n")
                selected = self.selection(base)
                self.assertEqual(selected.paths, [target])
                self.assertTrue(selected.full)
                self.assertEqual(selected.affected, sorted(self.packages))
                self.write(target, self.plain)

    def test_markdown_uses_the_scanned_view_for_spaced_registered_paths(self):
        directory = "api/components/:(glob) helper [1]"
        target = directory + "/src/two words.rs"
        with_option = target + " --number"
        self.extra_packages["helper"] = directory
        graph = Graph(self.checkout, self.metadata(self.root), self.inputs)
        self.write(target, self.plain)
        self.write(self.docs, f"Read `{self.root / with_option}`.\n")
        base = self.commit(target, self.docs)
        self.write(with_option, self.plain)
        self.commit(with_option)
        self.assertEqual(literal_reads(self.checkout, base, graph), {target})
        self.assertEqual(literal_reads(self.checkout, "HEAD", graph), {with_option})
        self.assertEqual(literal_reads(self.checkout, None, graph), {with_option})
        self.write(self.docs, f'Read `cat --number "{self.root / target}"`.\n')
        self.assertEqual(literal_reads(self.checkout, None, graph, readers={self.docs}), {target})

    def test_suite_prefix_also_resolves_from_the_reader_package(self):
        reference = self.suite + "/helper/src/lib.rs"
        directory = "api/crates/application/" + self.suite + "/helper"
        target = directory + "/src/lib.rs"
        manifest = directory + "/Cargo.toml"
        self.extra_packages["helper"] = directory
        self.packages = self.metadata(self.root)
        graph = Graph(self.checkout, self.packages, self.inputs)
        self.write(manifest, '[package]\nname = "helper"\n')
        self.write(target, self.plain)
        self.write(self.reader, f'fn f() {{ let _ = std::fs::read("{reference}"); }}\n')
        base = self.commit(self.reader, target, manifest)
        for ref in (base, "HEAD", None):
            self.assertIn(target, literal_reads(self.checkout, ref, graph))
        self.write(target, "// changed shared input\n")
        self.assertTrue(self.selection(base).full)

    def test_suite_includes_a_reader_in_another_workspace_package_root(self):
        directory = "api/components/helper [1]"
        helper = directory + "/src/lib.rs"
        manifest = directory + "/Cargo.toml"
        decoy = "api/components/helper 1/src/lib.rs"
        self.extra_packages["helper"] = directory
        self.packages = self.metadata(self.root)
        graph = Graph(self.checkout, self.packages, self.inputs)
        self.write(manifest, '[package]\nname = "helper"\n')
        self.write(helper, 'const SOURCE: &str = include_str!("../../../crates/library/src/two words.rs");\n')
        self.write(decoy, 'const OTHER: &str = include_str!(computed_path!());\n')
        self.write(self.target, 'include!("../../components/helper [1]/src/lib.rs");\n')
        base = self.commit(manifest, helper, decoy, self.target)
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, graph), {helper, self.fixture})
        self.write(self.fixture, "// changed shared input\n")
        selected = self.selection(base)
        self.assertEqual(selected.paths, [self.fixture])
        self.assertTrue(selected.full)
        self.assertIn("suite", selected.affected)

    def test_renamed_cargo_dependency_selects_suite_but_keeps_proofs_with_product(self):
        self.write(self.reader, "// changed application\n")
        self.commit(self.reader)
        selected = self.selection()
        self.assertFalse(selected.full)
        self.assertEqual(selected.crates, ["application"])
        self.assertEqual(selected.affected, ["application", "suite"])
        self.assertEqual(selected.proof_crates, ["application"])
        self.assertEqual(selected.integration_suites["suite"].targets, ("services",))

    def test_suite_reader_keeps_transitive_borrowed_modules(self):
        borrowed = self.source + "/borrowed.rs"
        step = self.source + "/step.rs"
        leaf = self.source + "/leaf.rs"
        self.write(self.target, '#[path = "../../crates/library/src"] mod fixtures {\n'
                   '    #[path = "borrowed.rs"] mod borrowed;\n}\n')
        self.write(borrowed, '#[path = "step.rs"] mod step;\n')
        self.write(step, '#[path = "leaf.rs"] mod leaf;\n')
        self.write(leaf, self.plain)
        base = self.commit(self.target, borrowed, step, leaf)
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, self.graph), {borrowed, step, leaf})
        self.write(leaf, "// changed transitive input\n")
        selected = self.selection(base)
        self.assertEqual(selected.paths, [leaf])
        self.assertTrue(selected.full)
        self.assertIn("suite", selected.affected)
        self.assertIn("suite", selected.crates)
        self.assertNotIn("suite", selected.proof_crates)
        self.write(leaf, self.plain)
        self.write(self.fixture, "// changed sibling\n")
        selected = self.selection(base)
        self.assertEqual(selected.paths, [self.fixture])
        self.assertFalse(selected.full)
        self.assertEqual(selected.affected, ["library"])

    def test_model_and_check_inputs_keep_shared_ownership(self):
        model = self.suite + "/models/lease/cases.json"
        checks = self.suite + "/checks/checks.json"
        self.assertIsNone(self.graph.owner(model))
        self.assertIsNone(self.graph.owner(checks))
        self.assertEqual(self.graph.owner(self.target), "suite")
        model_code = self.suite + "/models/lease/client.rs"
        self.write(model_code, 'const EXAMPLE: &str = include_str!(computed_path!());\n')
        self.write(checks, json.dumps({"source": self.other}))
        self.write(self.docs, f"See `{model_code}` and `{checks}`.\n")
        base = self.commit(self.docs, model_code, checks)
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, self.graph), set())
        self.write(self.other, "// changed ordinary source\n")
        selected = self.selection(base)
        self.assertFalse(selected.full)
        self.assertEqual(selected.affected, ["unrelated"])

    def test_suite_edits_keep_the_existing_conservative_selection(self):
        for file in (self.target, self.suite_fixture, self.docs):
            with self.subTest(file=file):
                self.write(file, "// suite-only edit\n")
                selected = self.selection()
                self.assertEqual(selected.paths, [file])
                self.assertTrue(selected.full)
                self.assertEqual(selected.affected, sorted(self.packages))
                self.assertIn("suite", selected.crates)
                self.assertNotIn("suite", selected.proof_crates)
                self.write(file, self.plain)

    def test_integration_suite_cannot_hide_an_acceptance_entry_in_either_base_layout(self):
        current = "api/formal/accepted.tsv"
        legacy = ".agents/skills/cma-crate-change/data/accepted.tsv"
        header = "crate\tboundary-test\tproved\tmodels\n"
        entry = "suite\tcargo nextest run -p suite --test services --locked\t1\t-\n"
        self.write(current, header + entry)
        new_base = self.commit(current)
        with self.assertRaises(Refusal) as error:
            self.selection(new_base)
        self.assertEqual(error.exception.code, "ACCEPT-ENTRY")
        self.write(legacy, header + entry)
        (self.root / current).unlink()
        old_base = self.commit(current, legacy)
        (self.root / legacy).unlink()
        self.write(current, header)
        for base in (old_base, new_base):
            with self.subTest(base=base), self.assertRaises(Refusal) as error:
                self.selection(base)
            self.assertEqual(error.exception.code, "ACCEPT-ENTRY")
            self.assertIn("suite", str(error.exception))

    def test_acceptance_refuses_suite_as_a_product_crate(self):
        with self.assertRaises(Refusal) as result:
            select(self.checkout, self.packages, self.base, ["suite"], "acceptance")
        self.assertEqual(result.exception.code, "CLI-OPTIONS")

    def test_product_target_cannot_be_hidden_in_a_test_suite(self):
        self.packages["suite"]["targets"].append({"kind": ["lib"], "src_path": str(self.root / self.target)})
        self.write(self.target, "// changed product source\n")
        with self.assertRaises(Refusal) as result:
            self.selection()
        self.assertEqual(result.exception.code, "BOUNDARY-TARGET")

    def test_api_prefixed_commands_and_quoted_prose_keep_cross_package_targets(self):
        lib = self.source + "/lib.rs"
        self.write(lib, self.plain)
        self.commit(lib)
        for reader, text, expected, edit in (
            (self.reader, f"// Run `api/formal/run.sh {lib} --check`.", {lib}, lib),
            (self.reader, "// Run `api/formal/run.sh ../library/src/lib.rs`.", {lib}, lib),
            (self.reader, f"// Run `api/formal/run.sh {lib} {self.other}`.", {lib, self.other}, lib),
            (self.reader, '// "api/formal/run.sh checks `../../library/src/lib.rs`"', {lib}, lib),
            (self.product_docs, f"Run `api/formal/run.sh {lib} --check`.", {lib}, lib),
            (self.product_docs, "Run `api/formal/run.sh ../library/src/lib.rs`.", {lib}, lib),
            (self.product_docs, f"Run `api/formal/run.sh {lib} {self.other}`.", {lib, self.other}, lib),
            (self.docs, f'Run `api/formal/run.sh "{self.fixture}" --check`.', {self.fixture}, self.fixture),
            (self.product_docs, f"See 'the fixture at {lib}, and check it.'", {lib}, lib),
            (self.product_docs, f'Note: "Edit {lib}, then run the test."', {lib}, lib),
            (self.product_docs, f'Note: "See \'{self.fixture}\' first."', {self.fixture}, self.fixture),
        ):
            with self.subTest(reader=reader, text=text):
                self.write(reader, text + "\n")
                base = self.commit(reader)
                try:
                    for ref in (base, "HEAD", None):
                        self.assertEqual(literal_reads(self.checkout, ref, self.graph), expected)
                    self.write(edit, "// changed shared input\n")
                    self.assertTrue(self.selection(base).full)
                finally:
                    self.write(edit, self.plain)
                    self.write(reader, self.plain)
                    self.commit(reader)

    def test_prefixed_suite_references_and_spaced_api_package_dir(self):
        directory = "api/components/my api"
        target = directory + "/src/lib.rs"
        self.extra_packages["myapi"] = directory
        self.packages = self.metadata(self.root)
        graph = Graph(self.checkout, self.packages, self.inputs)
        self.write(target, self.plain)
        self.commit(target)
        for reader, text, expected in (
            (self.product_docs, f'Read "/export path/repo/{self.suite_fixture}" for the fixture.',
             {self.suite_fixture}),
            (self.reader, f'const Y: &str = "file:///repo/{self.suite_fixture}";',
             {self.suite_fixture}),
            (self.docs, f"Read `{target}`.", {target}),
            (self.docs, f"Read `{target} --number`.", {target}),
        ):
            with self.subTest(reader=reader, text=text):
                self.write(reader, text + "\n")
                base = self.commit(reader)
                try:
                    for ref in (base, "HEAD", None):
                        self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                finally:
                    self.write(reader, self.plain)
                    self.commit(reader)
