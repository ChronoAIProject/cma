"""Package selection over committed and tracked working-tree inputs."""

import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from context import Checkout
from model_drift import changes_since, diff
from proof_pipeline import own_tables
from refusals import Refusal
from scope import Graph, changed_against_tree, literal_reads, select
from source_paths import grep_rows


class WorktreeSelection(unittest.TestCase):
    target = "api/crates/parent/child/src/lib.rs"
    reader = "api/crates/reader/src/lib.rs"
    unrelated = "api/crates/unrelated/src/lib.rs"
    plain = "pub const VALUE: u8 = 1;\n"
    include = 'const READ: &str = include_str!("../../parent/child/src/lib.rs");\n'

    def setUp(self):
        folder = self.enterContext(TemporaryDirectory())
        self.root = Path(folder).resolve()
        self.checkout = Checkout(self.root / ".agents/skills/cma-crate-change")
        self.checkout.git("init", "-q")
        self.packages = {}
        sources = {
            "child": self.target,
            "parent": "api/crates/parent/src/lib.rs",
            "reader": self.reader,
            "unrelated": self.unrelated,
        }
        for name, path in sources.items():
            source = self.root / path
            source.parent.mkdir(parents=True)
            self.write(path, self.plain)
            self.packages[name] = {
                "manifest_path": str(source.parents[1] / "Cargo.toml"),
                "targets": [],
                "dependencies": [],
            }
        registry = self.checkout.skill / "data/product-inputs.json"
        registry.parent.mkdir(parents=True)
        registry.write_text(json.dumps({"shared_paths": [], "test_programs": [], "image_packages": {}}),
                            encoding="utf-8")
        self.base = self.commit(*sources.values(), registry.relative_to(self.root).as_posix())

    def write(self, path, contents):
        (self.root / path).write_text(contents, encoding="utf-8")

    def commit(self, *paths):
        self.checkout.git("add", "--", *paths)
        self.checkout.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                          "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                          "commit", "-q", "-s", "-m", "Fixture inputs")
        return self.checkout.revision("HEAD")

    def state(self):
        # Compare file and index bytes, modes and modification times, including Git objects.
        files = {}
        for path in self.root.rglob("*"):
            if path.is_file():
                stat = path.stat()
                files[path.relative_to(self.root)] = (path.read_bytes(), stat.st_mode, stat.st_mtime_ns)
        return files

    def selection(self, base=None):
        before = self.state()
        result = select(self.checkout, self.packages, base or self.base, [], "comparison")
        after = self.state()
        modified = sorted(str(path) for path in before.keys() | after.keys()
                          if before.get(path) != after.get(path))
        self.assertEqual(modified, [])
        return result

    def assert_full_selection(self, selected):
        self.assertTrue(selected.full)
        self.assertEqual(selected.reason, "shared or unowned input")
        self.assertEqual(selected.paths, [self.target, self.reader])
        self.assertEqual(selected.crates, ["child", "parent", "reader", "unrelated"])
        self.assertEqual(selected.affected, ["child", "parent", "reader", "unrelated"])

    def test_worktree_read_of_changed_input_matches_committed_selection(self):
        self.write(self.reader, "// staged reader change\n")
        self.checkout.git("add", "--", self.reader)
        self.write(self.reader, self.include)
        self.write(self.target, "// unstaged target change\n")
        working = self.selection()

        self.commit(self.reader, self.target)
        self.assert_full_selection(self.selection())
        self.assert_full_selection(working)

    def test_read_in_base_still_selects_all_after_removal(self):
        self.write(self.reader, self.include)
        base = self.commit(self.reader)
        self.write(self.reader, self.plain)
        self.write(self.target, "// changed input\n")
        self.commit(self.reader, self.target)
        self.assert_full_selection(self.selection(base))

    def test_read_in_head_still_selects_all_after_local_removal(self):
        self.write(self.reader, self.include)
        self.commit(self.reader)
        self.write(self.reader, "// removed read in the working tree\n")
        self.write(self.target, "// changed input\n")
        self.assert_full_selection(self.selection())

    def test_staged_read_removed_from_worktree_keeps_narrow_selection(self):
        self.write(self.reader, self.include)
        self.checkout.git("add", "--", self.reader)
        self.write(self.reader, "// local reader edit without the staged read\n")
        self.write(self.target, "// changed input\n")
        selected = self.selection()
        self.assertFalse(selected.full)
        self.assertEqual(selected.paths, [self.target, self.reader])
        self.assertEqual(selected.crates, ["child", "reader"])
        self.assertEqual(selected.affected, ["child", "reader"])

    def touch_unmodified_source(self):
        path = self.root / self.unrelated
        stat = path.stat()
        os.utime(path, ns=(stat.st_atime_ns, stat.st_mtime_ns - 1_000_000_000))

    def test_worktree_read_of_unchanged_input_keeps_narrow_selection(self):
        self.write(self.reader, self.include)
        self.touch_unmodified_source()
        selected = self.selection()
        self.assertFalse(selected.full)
        self.assertEqual(selected.reason, "package sources")
        self.assertEqual(selected.paths, [self.reader])
        self.assertEqual(selected.crates, ["reader"])
        self.assertEqual(selected.affected, ["reader"])

    def test_build_program_status_preserves_index_stat_data(self):
        program = "api/crates/reader/build.rs"
        self.write(program, "fn main() {}\n")
        registry = self.checkout.skill / "data/product-inputs.json"
        inputs = json.loads(registry.read_text(encoding="utf-8"))
        inputs["build_programs"] = {program: {"code": {}, "reads": []}}
        registry.write_text(json.dumps(inputs), encoding="utf-8")
        self.packages["reader"]["targets"] = [{"kind": ["custom-build"], "src_path": str(self.root / program)}]
        base = self.commit(program, registry.relative_to(self.root).as_posix())

        self.write(self.reader, "// ordinary working-tree edit\n")
        self.touch_unmodified_source()
        selected = self.selection(base)
        self.assertTrue(selected.full)
        self.assertEqual(selected.paths, [self.reader])
        self.assertEqual(selected.reason, "uncommitted API change with build programs")

    def test_split_index_is_unchanged_during_selection(self):
        self.checkout.git("update-index", "--split-index")
        self.write(self.reader, self.include)
        self.write(self.target, "// changed input\n")
        self.touch_unmodified_source()
        self.assert_full_selection(self.selection())

    def test_nested_comments_and_line_breaks_in_include(self):
        self.write(self.reader,
                   'const TEXT: &str = include_str /* outer /* inner */ comment */ !\n'
                   '  (concat!/* relative */("../../parent/", // directory\n'
                   '   "child", "/src/", "lib.rs"));\n')
        self.write(self.target, "// changed input\n")
        self.assert_full_selection(self.selection())

    def test_examples_inside_comments_or_strings_are_not_dynamic_reads(self):
        self.write(self.reader,
                   '// include_str!(unknown!())\n'
                   '/* /* nested */ include_bytes!(unknown!()) */\n'
                   'const EXAMPLE: &str = r#"include_str!(other!())"#;\n')
        self.write(self.target, "// changed input\n")
        selected = self.selection()
        self.assertFalse(selected.full)
        self.assertEqual(selected.crates, ["child", "reader"])

    def test_split_relative_include_keeps_the_readers_directory(self):
        self.write(self.target, r'const LOCAL: &str = include_str!(concat!("\x2e./", "src/lib.rs"));')
        parent = "api/crates/parent/src/lib.rs"
        self.write(parent, "// changed separately\n")
        selected = self.selection()
        self.assertFalse(selected.full)
        self.assertEqual(selected.crates, ["child", "parent"])

    def test_quoted_filename_is_not_a_reference_to_its_prefix(self):
        self.write(self.reader, 'const NAME: &str = "crates/parent/child/src/lib.rs backup.rs";\n')
        self.write(self.target, "// changed input\n")
        selected = self.selection()
        self.assertFalse(selected.full)
        self.assertEqual(selected.crates, ["child", "reader"])

    def test_model_and_proof_planning_preserve_both_indexes(self):
        for split in (False, True):
            if split:
                self.checkout.git("update-index", "--split-index")
            self.write(self.reader, self.include)
            self.touch_unmodified_source()
            before = self.state()
            self.assertEqual(changes_since(self.root, self.base, self.base, True), (self.base, {self.reader}))
            self.assertEqual(changes_since(self.root, self.base, self.base, False), (self.base, set()))
            self.assertEqual(diff(self.root, self.base, paths=(self.reader,)), {self.reader})
            own_tables(self.checkout, self.packages)
            self.assertEqual(changed_against_tree(self.checkout, self.base), {self.reader})
            self.assertEqual(self.state(), before)

    def test_literal_receiver_is_part_of_the_joined_path(self):
        parent = "api/crates/parent/src/lib.rs"
        self.write(self.target, "// changed input\n")
        for constructor in ("Path::new", "PathBuf::from"):
            with self.subTest(constructor=constructor):
                self.write(parent,
                           'fn path() -> std::path::PathBuf {\n'
                           f'    std::path::{constructor}(concat!(env!("CARGO_MANIFEST_DIR"), "/child"))\n'
                           '        . /* directory */ join("src")\n'
                           '        .\n'
                           '        join("lib.rs")\n'
                           '}\n')
                selected = self.selection()
                self.assertTrue(selected.full)
                self.assertEqual(selected.reason, "shared or unowned input")
                self.assertEqual(selected.paths, [self.target, parent])
                self.assertEqual(selected.affected, sorted(self.packages))

    def test_grep_record_boundaries_follow_the_path_separator(self):
        record = b"base:line\nname\r.rs\0a\r\nbase:other\0b\n"
        self.assertEqual(list(grep_rows(record, "base")), [("line\nname\r.rs", "a\r\n"), ("other", "b\n")])
        for bad in (b"missing separator\n", b"base:\0x\n", b"other:path\0x\n", b"base:path\0x"):
            with self.subTest(record=bad), self.assertRaises(Refusal) as error:
                list(grep_rows(bad, "base"))
            self.assertEqual(error.exception.code, "INPUT-FORMAT")

    def test_newline_reader_preserves_exact_targets(self):
        source = "api/crates/parent/src/line\nname.rs"
        inventory = "api/crates/parent/src/line\nname.json"
        self.write(source, 'const NAME: &str = concat!("a", "b");\n')
        self.write(inventory, '{"input":"crates/parent/child/tests/fixture.rs"}\n')
        base = self.commit(source, inventory)
        self.write(self.target, "// changed\n")
        selected = self.selection(base)
        self.assertFalse(selected.full)
        self.assertEqual(selected.affected, ["child"])
        self.write(source, 'const INPUT: &str = include_str!(concat!("../child/", "src/lib.rs"));\n')
        head = self.commit(source)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for revision in (head, None):
            self.assertEqual(literal_reads(self.checkout, revision, graph),
                             {self.target, "api/crates/parent/child/tests/fixture.rs"})
        self.assertTrue(self.selection(head).full)

    def test_rust_paths_ignore_comment_fragments_and_preserve_escaped_names(self):
        source = "api/crates/parent/src/lib.rs"
        sample = 'include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/child/src/lib.rs"))'
        self.write(source,
                   f'// {sample}\n/* outer /* nested */\n{sample} */\n'
                   '// See api/crates/parent/child/src/example.rs\n'
                   'const BYTES: &[u8] = b"\\xff";\n'
                   'const NAME: &str = include_str!("../child/src/lib.rs\\u{20}backup.rs");\n')
        base = self.commit(source)
        self.write(self.target, "// changed\n")
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for revision in (base, None):
            self.assertEqual(literal_reads(self.checkout, revision, graph),
                             {self.target + " backup.rs", "api/crates/parent/child/src/example.rs"})
        self.assertFalse(self.selection(base).full)

    def test_static_path_extensions_select_the_nested_owner(self):
        parent = "api/crates/parent/src/lib.rs"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        self.write(self.target, "// changed\n")
        constructor = 'Path::new(std::concat!(core::env!("CARGO_MANIFEST_DIR", "missing"), "/child"))'
        for expression, expected in (
            (constructor + '.join("src").join(name)', self.target.rsplit("/", 1)[0]),
            (constructor + '.to_path_buf().as_path().join(Path::new("src")).join("lib.rs")', self.target),
            ('(Path::new::<str>("child")).join("src/lib.rs")', self.target),
            ('Path::new("child/\\\n    src/lib.rs")', self.target),
            ('let mut path = PathBuf::from(String::from("child")); path.push("src"); path.push("lib.rs")',
             self.target),
        ):
            with self.subTest(expression=expression):
                self.write(parent, expression + ';\n')
                self.assertEqual(literal_reads(self.checkout, None, graph), {expected})
                selected = self.selection()
                self.assertTrue(selected.full)
                self.assertEqual(selected.affected, sorted(self.packages))

    def test_local_steps_and_different_bindings_do_not_extend_a_path(self):
        parent = "api/crates/parent/src/lib.rs"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        self.write(parent, 'let mut path = PathBuf::from("child"); other.push("src"); other.push("lib.rs");\n')
        self.write(self.target, 'Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).join("../src/local.rs");\n')
        self.assertEqual(literal_reads(self.checkout, None, graph), set())
        self.assertFalse(self.selection().full)

    def test_path_expression_depth_limit_is_conservative(self):
        expression = "concat!(" * 40 + '"child"' + ")" * 40
        self.write(self.reader, f'Path::new({expression}).join("src/lib.rs");\n')
        self.write(self.target, "// changed\n")
        self.assert_full_selection(self.selection())

    def test_quoted_shared_inputs_are_complete_unix_filenames(self):
        source = "api/crates/parent/src/lib.rs"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        directory = "api/crates/parent/child/src/"
        for text, name in (
            (r'include_str!("../child/src/lib.rs\\extra.rs")', r"lib.rs\extra.rs"),
            (r'include_str!(r#"../child/src/lib.rs\extra.rs"#)', r"lib.rs\extra.rs"),
            (r'include_str!(concat!("../child/src/lib.rs", "\\extra.rs"))', r"lib.rs\extra.rs"),
            ('// Fixture "api/crates/parent/child/src/lib.rs extra.rs"', "lib.rs extra.rs"),
        ):
            with self.subTest(text=text):
                self.write(source, text + "\n")
                self.assertEqual(literal_reads(self.checkout, None, graph), {directory + name})
        self.write(self.target, "// prefix only\n")
        self.assertFalse(self.selection().full)
