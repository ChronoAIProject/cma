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

    def test_directory_roots_with_trailing_separators_preserve_ownership(self):
        parent = "api/crates/parent/src/lib.rs"
        cases = (
            ("src", 'std::path::Path::new("src/")'),
            ("tests", 'concat!(env!("CARGO_MANIFEST_DIR"), "/tests/")'),
        )
        for directory, expression in cases:
            with self.subTest(directory=directory):
                local = f"api/crates/parent/{directory}/local.rs"
                nested = f"api/crates/parent/{directory}/components/leaf"
                nested_source = f"{nested}/src/lib.rs"
                (self.root / nested_source).parent.mkdir(parents=True)
                self.packages["leaf"] = {
                    "manifest_path": str(self.root / nested / "Cargo.toml"),
                    "targets": [],
                    "dependencies": [],
                }
                self.write(parent, f"fn entries() {{ let _ = std::fs::read_dir({expression}); }}\n")
                self.write(local, self.plain)
                self.write(nested_source, self.plain)
                base = self.commit(parent, local, nested_source)
                graph = Graph(self.checkout, self.packages, {"test_programs": []})
                self.assertEqual(graph.owner(local), "parent")
                self.assertEqual(graph.owner(nested_source), "leaf")
                self.write(local, "// local change\n")
                local_selection = self.selection(base)
                self.write(local, self.plain)
                self.assertFalse(local_selection.full)
                self.write(nested_source, "// nested change\n")
                selected = self.selection(base)
                self.write(nested_source, self.plain)
                self.assertEqual(selected.paths, [nested_source])
                self.assertTrue(selected.full)
                self.assertEqual(literal_reads(self.checkout, base, graph), {nested})

    def test_bare_directory_name_in_non_path_string_keeps_selection_narrow(self):
        parent = "api/crates/parent/src/lib.rs"
        nested = "api/crates/parent/src/components/leaf"
        nested_source = f"{nested}/src/lib.rs"
        (self.root / nested_source).parent.mkdir(parents=True)
        self.packages["leaf"] = {
            "manifest_path": str(self.root / nested / "Cargo.toml"),
            "targets": [],
            "dependencies": [],
        }
        self.write(parent, 'fn label() -> String { let _ = std::path::Path::new("assets"); format!("src") }\n')
        self.write(nested_source, self.plain)
        base = self.commit(parent, nested_source)
        self.write(nested_source, "// nested change\n")
        selected = self.selection(base)
        self.assertEqual(selected.paths, [nested_source])
        self.assertFalse(selected.full)
        self.assertEqual(selected.crates, ["leaf"])

    def test_custom_read_dir_keeps_other_literal_arguments_visible(self):
        parent = "api/crates/parent/src/lib.rs"
        self.write(parent, '''
struct Reader;
impl Reader {
    fn read_dir(&self, _label: &str, path: &str) {
        let _ = std::fs::read_dir(path);
    }
}
fn entries() { Reader.read_dir("fixture", "child/src"); }
''')
        base = self.commit(parent)
        self.write(self.target, "// nested change\n")
        selected = self.selection(base)
        self.assertEqual(selected.paths, [self.target])
        self.assertTrue(selected.full)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        self.assertEqual(literal_reads(self.checkout, base, graph), {self.target.rsplit("/", 1)[0]})

    def test_documentation_references_preserve_path_boundaries(self):
        directory = "api/crates/parent/child/src/"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for text, name in (
            (f'// "Read `{directory}two words.rs` first."', "two words.rs"),
            ('/* "Read `../child/src/lib.rs`." */', "lib.rs"),
            (f'// "Edit {directory}lib.rs, then run the test."', "lib.rs"),
            (f'// Fixture "{directory}lib.rs `copy`.rs".', "lib.rs `copy`.rs"),
        ):
            with self.subTest(text=text):
                self.write("api/crates/parent/src/lib.rs", text + "\n")
                self.assertEqual(literal_reads(self.checkout, None, graph), {directory + name})

    def test_escaped_non_rust_paths_refer_to_one_filename(self):
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        path = r"api/crates/parent/child/src/one\slash.rs"
        for suffix, text in (
            ("json", json.dumps({"file": path})),
            ("sh", 'cat "' + path.replace("\\", "\\\\") + '"'),
        ):
            with self.subTest(suffix=suffix):
                reader = "api/crates/parent/src/inputs." + suffix
                self.write(reader, text + "\n")
                revision = self.commit(reader)
                for ref in (revision, None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), {path})

    def test_relative_include_uses_only_the_source_directory(self):
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        nested = "api/crates/parent/child/src/crates/unrelated/src/lib.rs"
        self.write("api/crates/parent/src/lib.rs",
                   'const S: &str = include_str!("../child/src/crates/unrelated/src/lib.rs");\n')
        self.assertEqual(literal_reads(self.checkout, None, graph), {nested})
        self.write(self.unrelated, "// Unrelated edit\n")
        self.assertFalse(self.selection().full)

    def test_directory_reads_reach_nested_packages_with_type_arguments_and_subpaths(self):
        parent = "api/crates/parent/src/lib.rs"
        local = "api/crates/parent/src/local.rs"
        nested = "api/crates/parent/src/components/leaf"
        source = nested + "/src/lib.rs"
        (self.root / source).parent.mkdir(parents=True)
        self.write(source, self.plain)
        self.write(local, self.plain)
        self.packages["leaf"] = {
            "manifest_path": str(self.root / nested / "Cargo.toml"),
            "targets": [],
            "dependencies": [],
        }
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        self.assertEqual(graph.owner(source), "leaf")
        self.assertEqual(graph.owner(parent), "parent")
        for expression in (
            'std::fs::read_dir("src")',
            'std::fs::read_dir::<&str>("src")',
            'std::fs::read_dir::<&<String as std::ops::Deref>::Target>("src")',
            'std::fs::read_dir::<&< (String, (u8, u8)) as FixturePath>::Target>((("src")))',
            'std::fs::read_dir("src/.")',
            'std::fs::read_dir("src/components")',
            'std::fs::read_dir(std::path::Path::new("src").join("components"))',
            'std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/components"))',
            'std::fs::read_dir(concat!("s", "rc"))',
        ):
            with self.subTest(expression=expression):
                self.write(parent, "trait FixturePath { type Target: ?Sized; }\n"
                           "impl FixturePath for (String, (u8, u8)) { type Target = str; }\n"
                           f"fn entries() {{ let _ = {expression}; }}\n")
                base = self.commit(parent, source, local)
                self.write(source, "// nested edit\n")
                selected = self.selection(base)
                self.write(source, self.plain)
                self.assertEqual(selected.paths, [source])
                self.assertTrue(selected.full)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), {nested})
                for edit, owner in ((local, "parent"), (self.unrelated, "unrelated")):
                    self.write(edit, "// unrelated edit\n")
                    unrelated = self.selection(base)
                    self.write(edit, self.plain)
                    self.assertEqual(unrelated.paths, [edit])
                    self.assertFalse(unrelated.full)
                    self.assertEqual(unrelated.crates, [owner])

        for expression in ('concat!("s", "rc")', 'format!("src")', 'r#"read_dir::<&str>("src")"#'):
            with self.subTest(label=expression):
                self.write(parent, f"fn label() {{ let _ = {expression}; }}\n")
                base = self.commit(parent)
                self.write(source, "// nested edit\n")
                selected = self.selection(base)
                self.write(source, self.plain)
                self.assertFalse(selected.full)
                self.assertEqual(literal_reads(self.checkout, base, graph), set())

    def test_named_and_wrapped_directory_reads_cover_nested_members(self):
        parent = "api/crates/parent/src/lib.rs"
        nested = "api/crates/parent/src/components/leaf"
        source = nested + "/src/lib.rs"
        (self.root / source).parent.mkdir(parents=True)
        self.write(source, self.plain)
        self.packages["leaf"] = {
            "manifest_path": str(self.root / nested / "Cargo.toml"),
            "targets": [],
            "dependencies": [],
        }
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for body in (
            'use std::fs::read_dir as entries; fn list() { let _ = entries("src"); }',
            '#!/usr/bin/env -S rust-script # [fixture script\n'
            'fn list() { let _ = std::fs::read_dir("src"); }',
            '\ufeff#!/usr/bin/env -S rust-script # [fixture script\n'
            'fn list() { let _ = std::fs::read_dir("src"); }',
            'fn list() { let _ = std::fs::r#read_dir::<&str>("src"); }',
            'use std::fs::read_dir as r#entries; fn list() { let _ = entries("src"); }',
            'use std::fs::read_dir as entries; fn list() { let _ = r#entries("src"); }',
            'struct Reader; impl Reader { fn r#read_dir(&self, _: &str, path: &str) { '
            'let _ = std::fs::read_dir(path); } } '
            'fn list() { Reader.r#read_dir("fixture", "src"); }',
            'fn list() { let _ = entries::<&str>("src/components"); } '
            'use std::fs::{read_dir /* local */ as entries};',
            'struct Reader; impl Reader { fn read_dir(&self, _: &str, path: &str) { '
            'let _ = std::fs::read_dir(path); } } '
            'fn list() { Reader.read_dir("fixture", concat!("s", "rc")); }',
        ):
            with self.subTest(body=body):
                self.write(parent, body + "\n")
                base = self.commit(parent, source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), {nested})
                self.write(source, "// change\n")
                self.assertTrue(self.selection(base).full)
                self.write(source, self.plain)
                self.write(self.unrelated, "// another package\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.unrelated, self.plain)
        for body in (
            'const TEXT: &str = "use std::fs::read_dir as entries;";',
            'const TEXT: &str = r#"read_dir("fixture", "src")"#;',
            '/* use std::fs::read_dir as entries; */',
            '#[doc = stringify!(std::fs::read_dir as entries)]',
            '\ufeff#! /* inner attribute */ [doc = stringify!(std::fs::read_dir as entries)]',
            '#[cfg_attr(test, doc = stringify!([use std::fs::read_dir as entries;]))]',
            'fn test() { let _ = std::fs::read_dir("assets"); }',
        ):
            with self.subTest(prose=body):
                self.write(parent, body + ' fn entries(_: &str) {} fn f() { entries("src"); }\n')
                self.assertEqual(literal_reads(self.checkout, None, graph), set())

    def test_manifest_include_does_not_treat_a_directory_as_the_workspace_root(self):
        parent = "api/crates/parent/src/lib.rs"
        nested = "api/crates/parent/child/src/crates/unrelated/src/lib.rs"
        (self.root / nested).parent.mkdir(parents=True)
        self.write(nested, self.plain)
        self.write(parent, 'const S: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), '
                           '"/child/src/crates/unrelated/src/lib.rs"));\n')
        base = self.commit(parent, nested)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        self.assertEqual(graph.owner(nested), "child")
        self.assertEqual(graph.owner(self.unrelated), "unrelated")
        self.write(nested, "// included edit\n")
        self.assertTrue(self.selection(base).full)
        self.write(nested, self.plain)
        self.write(self.unrelated, "// unrelated edit\n")
        self.assertFalse(self.selection(base).full)
        self.assertEqual(literal_reads(self.checkout, base, graph), {nested})

    def test_markdown_path_with_spaces_in_a_comment_is_one_reference(self):
        parent = "api/crates/parent/src/lib.rs"
        target = "api/crates/parent/child/src/two words.rs"
        self.write(target, self.plain)
        self.write(parent, f"// Copy `{target}` first.\n")
        base = self.commit(parent, target)
        self.write(target, "// shared edit\n")
        self.assertTrue(self.selection(base).full)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        self.assertEqual(literal_reads(self.checkout, base, graph), {target})

    def test_escaped_json_path_survives_candidate_filtering(self):
        reader = "api/crates/parent/src/input.json"
        value = json.dumps({"path": self.target}).replace("/src/", r"/\u0073rc/")
        self.assertEqual(json.loads(value)["path"], self.target)
        self.write(reader, value)
        base = self.commit(reader)
        self.write(self.target, "// shared edit\n")
        self.assertTrue(self.selection(base).full)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        self.assertEqual(literal_reads(self.checkout, base, graph), {self.target})

    def test_rust_path_origins_and_literal_punctuation(self):
        parent = "api/crates/parent/src/lib.rs"
        directory = "api/crates/parent/child/src/crates/unrelated/src/"
        target = directory + "lib.rs"
        dotted = directory + "lib.rs."
        (self.root / target).parent.mkdir(parents=True)
        for name in (target, dotted):
            self.write(name, self.plain)
        self.commit(target, dotted)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for snippet, expected in (
            ('const S: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), '
             '"/child/src/", "crates/unrelated/src/lib.rs."));', {dotted}),
            (f'const S: &str = include_str!({json.dumps(str(self.root / target))});', {target}),
            (f'const S: &str = include_str!({json.dumps("/outside/" + target)});', set()),
            ('#[path = "../child/src/crates/unrelated/src/lib.rs"] mod fixture;', {target}),
            ('mod one { #[path = "../../child/src/crates/unrelated/src/lib.rs"] mod fixture; }',
             {target}),
            ('#[path = "../child/src/crates/unrelated/src"] mod one {'
             ' #[path = "lib.rs"] mod fixture; }', {target}),
            ('fn path() { let _ = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))'
             '.join("child").join("src/crates/unrelated/src/lib.rs"); }', {target}),
            ('fn path() { let _ = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))'
             '.join("/src/crates/unrelated/src/lib.rs"); }', set()),
            ('/// ~~~no_run\n'
             '/// let _ = std::fs::read_to_string(concat!(\n'
             '///     env!("CARGO_MANIFEST_DIR"), "/child/src/crates/unrelated/src/lib.rs"));\n'
             '/// ~~~\npub fn example() {}', {target}),
            ('/// ~~~text\n/// let _ = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), '
             '"/child/src/crates/unrelated/src/lib.rs"));\n/// ~~~\npub fn example() {}', set()),
        ):
            with self.subTest(snippet=snippet):
                self.write(parent, snippet + "\n")
                base = self.commit(parent)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(target, "// ordinary Rust edit\n")
                selection = self.selection(base)
                self.write(target, self.plain)
                self.assertEqual(selection.paths, [target])
                self.assertEqual(selection.full, target in expected)
                self.write(self.unrelated, "// unrelated Rust edit\n")
                selection = self.selection(base)
                self.write(self.unrelated, self.plain)
                self.assertEqual(selection.crates, ["unrelated"])
                self.assertFalse(selection.full)

    def test_inline_module_path_submodules_and_concat_attributes(self):
        parent = "api/crates/parent/src/lib.rs"
        helper = "api/crates/parent/src/helper.rs"
        child_extra = "api/crates/parent/child/src/extra.rs"
        child_sub = "api/crates/parent/child/src/sub/lib.rs"
        archived = "api/crates/parent/child/src/crates/unrelated/src/lib.rs"
        (self.root / child_sub).parent.mkdir(parents=True)
        (self.root / archived).parent.mkdir(parents=True)
        for path in (helper, child_extra, child_sub, archived):
            self.write(path, self.plain)
        self.commit(helper, child_extra, child_sub, archived)
        self.packages["parent"]["targets"] = [{"kind": ["lib"], "src_path": str(self.root / parent)}]
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        cases = (
            (parent, '#[path = "../child/src"] mod one { mod lib; }', self.target, child_extra,
             {self.target, "api/crates/parent/child/src/lib/mod.rs"}),
            (parent, '#[path = "../child/src"] mod one { mod sub { mod lib; } }', child_sub, child_extra,
             {child_sub, "api/crates/parent/child/src/sub/lib/mod.rs"}),
            (parent, '#[path = "../child/src"] mod one { #[path = concat!("lib", ".rs")] mod fixture; }',
             self.target, self.unrelated, {self.target}),
            (parent, '#[path = "../child/src"] mod one { #[cfg_attr(all(), path = "lib.rs")] mod fixture; }',
             self.target, self.unrelated, {"api/crates/parent/child/src"}),
            (parent, '#[path = concat!("../child/src/crates/unrelated/src/", "lib.rs")] mod archive;',
             archived, self.unrelated, {archived}),
            (parent, '#[path = concat!(env!("CARGO_MANIFEST_DIR"), "/child/src")] mod one { mod lib; }',
             self.target, child_extra, {self.target, "api/crates/parent/child/src/lib/mod.rs"}),
            (helper, '#[path = "../child/src"] mod one { #[path = "lib.rs"] mod fixture; }',
             self.target, self.unrelated, {self.target}),
        )
        for source, snippet, edit, other_edit, expected in cases:
            with self.subTest(source=source, snippet=snippet):
                self.write(source, snippet + "\n")
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(edit, "// shared edit\n")
                self.assertTrue(self.selection(base).full)
                self.write(edit, self.plain)
                self.write(other_edit, "// unrelated edit\n")
                self.assertFalse(self.selection(base).full)
                self.write(other_edit, self.plain)
                self.write(source, self.plain)
                self.commit(source)

    def test_shell_assignments_and_backtick_commands_preserve_targets(self):
        parent = "api/crates/parent/src/lib.rs"
        script = "api/crates/parent/tests/fixture.sh"
        spaced = "api/crates/parent/child/src/two words.rs"
        (self.root / script).parent.mkdir(parents=True)
        self.write(spaced, self.plain)
        self.commit(spaced)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for source, snippet, edit, expected in (
            (script, 'FILE="../child/src/lib.rs"\ncat "$FILE"', self.target, {self.target}),
            (script, 'TARGET="child/src/lib.rs"\ncat "$TARGET"', self.target, {self.target}),
            (script, 'diff --from-file=../child/src/lib.rs other.rs', self.target, {self.target}),
            (script, 'FILE="child/src/two words.rs"\ncat "$FILE"', spaced, {spaced}),
            (parent, '// Run `cat ../child/src/lib.rs` and compare.', self.target, {self.target}),
            (parent, '// Run `cat api/crates/parent/child/src/lib.rs --number` first.',
             self.target, {self.target}),
            (parent, '// Run `diff api/crates/parent/child/src/lib.rs api/crates/unrelated/src/lib.rs`.',
             self.target, {self.target, self.unrelated}),
        ):
            with self.subTest(source=source, snippet=snippet):
                self.write(source, snippet + "\n")
                base = self.commit(source)
                self.assertEqual(literal_reads(self.checkout, base, graph), expected)
                self.write(edit, "// shared edit\n")
                self.assertTrue(self.selection(base).full)
                self.write(edit, self.plain)
                self.write(source, self.plain)
                self.commit(source)

    def test_qualified_concat_generic_path_builders_and_doctests(self):
        parent = "api/crates/parent/src/lib.rs"
        local = "api/crates/parent/src/local.rs"
        nested = "api/crates/parent/src/components/leaf"
        leaf_source = nested + "/src/lib.rs"
        (self.root / leaf_source).parent.mkdir(parents=True)
        self.write(leaf_source, self.plain)
        self.write(local, self.plain)
        self.packages["leaf"] = {
            "manifest_path": str(self.root / nested / "Cargo.toml"),
            "targets": [],
            "dependencies": [],
        }
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        cases = (
            ('fn f() { let _ = std::fs::read_dir(std::concat!("s", "rc")); }', leaf_source, local, {nested}),
            ('fn f() { let _ = ::std::fs::read_dir(::std::concat!("s", "rc")); }', leaf_source, local, {nested}),
            ('fn f() { let _ = std::fs::read_dir(core::concat!("src", "/components")); }', leaf_source, local, {nested}),
            ('fn f() { let _ = std::fs::read_dir(String::from("src")); }', leaf_source, local, {nested}),
            ('fn f() { let _ = std::fs::read_dir::<<() as Tag<\'/\'>>::P>("src"); }', leaf_source, local, {nested}),
            ('fn f(root: &std::path::Path) { let _ = root.join::<&str>("child").join("src").join("lib.rs"); }',
             self.target, self.unrelated, {self.target}),
            ('fn f() { let _ = std::path::Path::new::<&<String as std::ops::Deref>::Target>("src"); }',
             leaf_source, local, {nested}),
            ('fn f() { let mut p = ::std::path::PathBuf::from("child"); p.push::<&str>("src"); p.push("lib.rs"); }',
             self.target, self.unrelated, {self.target}),
            ('fn f() { let mut p = std::path::PathBuf::new(); p.push("child"); p.push("src"); p.push("lib.rs"); }',
             self.target, self.unrelated, {self.target}),
            ('fn f() { let _ = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/child")); }',
             self.target, local, {"api/crates/parent/child"}),
            ('fn f() { let _ = std::fs::read_dir(env!("CARGO_MANIFEST_DIR")); }',
             self.target, local, {"api/crates/parent/child", nested}),
            ('/// ```no_run\n/// let _ = std::fs::read_to_string("child/src/lib.rs");\n/// ```\npub fn e() {}',
             self.target, self.unrelated, {self.target}),
            ('/// ```compile_fail\n/// const S: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/child/src/lib.rs"));\n/// ```\npub fn e() {}',
             self.target, self.unrelated, {self.target}),
            ('/// ```no_run\r\n/// let _ = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/child/src/lib.rs"));\r\n/// ```\r\npub fn e() {}',
             self.target, self.unrelated, {self.target}),
        )
        for snippet, edit, other_edit, expected in cases:
            with self.subTest(snippet=snippet):
                (self.root / parent).write_bytes((snippet + "\n").encode("utf-8"))
                base = self.commit(parent, leaf_source, local)
                self.assertEqual(literal_reads(self.checkout, base, graph), expected)
                self.write(edit, "// shared edit\n")
                self.assertTrue(self.selection(base).full)
                self.write(edit, self.plain)
                self.write(other_edit, "// unrelated edit\n")
                self.assertFalse(self.selection(base).full)
                self.write(other_edit, self.plain)

    def test_literal_script_inputs_and_indented_examples_match_exact_files(self):
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        parent = "api/crates/parent/src/lib.rs"
        script = "api/crates/parent/tests/reader"
        spaced = "api/crates/parent/child/src/two words.rs"
        (self.root / script).parent.mkdir(parents=True)
        self.write(spaced, self.plain)
        self.commit(spaced)
        for reader, body, target in (
            (script + ".sh", 'cat api/crates/parent/child/"src"/lib.rs', self.target),
            (script + ".sh", "cat api/crates/parent/child/'src'/lib.rs", self.target),
            (script + ".py", "open('api/crates/parent/child/src/two words.rs')", spaced),
            (script + ".py", 'open("api/crates/parent/child/src/two words.rs")', spaced),
            (parent, '/// Example\n///\n///     let _ = std::fs::read_to_string("child/src/lib.rs");\n'
                     'pub fn example() {}', self.target),
        ):
            with self.subTest(reader=reader, body=body):
                self.write(reader, body + "\n")
                base = self.commit(reader)
                for view in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, view, graph), {target})
                self.write(target, "// input edit\n")
                self.assertTrue(self.selection(base).full)
                self.write(target, self.plain)
                self.write(self.unrelated, "// other package\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.unrelated, self.plain)
                self.write(reader, self.plain)
                self.commit(reader)

    def test_unresolved_includes_in_rust_examples_expand_the_comparison(self):
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for tag, expected in (("no_run", True), ("", True), ("text", False)):
            with self.subTest(tag=tag):
                self.write(self.reader, "/// ~~~" + tag + "\n"
                           "/// let _ = include_bytes!(fixture_path!());\n"
                           "/// ~~~\npub fn example() {}\n")
                base = self.commit(self.reader)
                for view in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, view, graph),
                                     {"api/crates"} if expected else set())
                self.write(self.target, "// input edit\n")
                self.assertEqual(self.selection(base).full, expected)
                self.write(self.target, self.plain)

    def test_directory_reads_use_checkout_absolute_paths_for_nested_members(self):
        parent = "api/crates/parent"
        child = parent + "/child"
        source = parent + "/src/lib.rs"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for directory, expected in (
            (self.root / parent, {child}),
            (self.root / child, {child}),
            (self.root / "api/crates", {child, "api/crates/reader", "api/crates/unrelated"}),
            (self.root, {child, "api/crates/reader", "api/crates/unrelated"}),
            (self.root / "api/..", {child, "api/crates/reader", "api/crates/unrelated"}),
            (self.root.parent / "elsewhere" / parent, set()),
        ):
            with self.subTest(directory=directory):
                self.write(source, f'fn list() {{ let _ = std::fs::read_dir({json.dumps(str(directory))}); }}\n')
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(self.target, "// target changed\n")
                self.assertEqual(self.selection(base).full, child in expected)
                self.write(self.target, self.plain)
                self.write(source, self.plain + "// local edit\n")
                self.assertFalse(self.selection(base).full)
                self.write(source, self.plain)
                self.commit(source)

    def test_literal_backtick_paths_do_not_select_filename_prefixes(self):
        parent = "api/crates/parent/src/lib.rs"
        nested = "api/crates/parent/child/src/lib.rs copy/src/lib.rs"
        backup = "api/crates/parent/child/src/lib.rs backup.txt"
        (self.root / nested).parent.mkdir(parents=True)
        for path in (nested, backup):
            self.write(path, self.plain)
        self.commit(nested, backup)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for path in (nested, backup):
            with self.subTest(path=path):
                self.write(parent, f"// Fixture `{path}`.\n")
                base = self.commit(parent)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), {path})
                self.write(path, "// shared change\n")
                self.assertTrue(self.selection(base).full)
                self.write(path, self.plain)
                self.write(self.target, "// different file\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.target, self.plain)

    def test_conditional_documentation_is_not_a_module_path_attribute(self):
        parent = "api/crates/parent/src/lib.rs"
        extra = "api/crates/parent/child/src/extra.rs"
        self.write(extra, self.plain)
        self.commit(extra)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        expected = {self.target, "api/crates/parent/child/src/lib/mod.rs"}
        attributes = (
            'doc = "path = sample"',
            'doc = stringify!(fixture, path = sample)',
            'cfg_attr(all(), doc = "path = sample")',
        )
        for attribute in attributes:
            with self.subTest(attribute=attribute):
                self.write(parent, '#[path = "../child/src"] mod one { '
                           f'#[cfg_attr(all(), {attribute})] mod lib; }}\n')
                base = self.commit(parent)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(self.target, "// shared change\n")
                self.assertTrue(self.selection(base).full)
                self.write(self.target, self.plain)
                self.write(extra, "// different file\n")
                self.assertFalse(self.selection(base).full)
                self.write(extra, self.plain)
        # Real conditional paths retain the conservative directory read.
        for attribute in ('path = "lib.rs"', 'r#path = "lib.rs"',
                          'cfg_attr(all(), path = "lib.rs")',
                          'cfg_attr(all(), r#path = "lib.rs")',
                          'r#cfg_attr(all(), path = "lib.rs")'):
            with self.subTest(attribute=attribute):
                self.write(parent, '#[path = "../child/src"] mod one { '
                           f'#[cfg_attr(all(), {attribute})] mod fixture; }}\n')
                base = self.commit(parent)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph),
                                     {"api/crates/parent/child/src"})
                self.write(self.target, "// shared change\n")
                self.assertTrue(self.selection(base).full)
                self.write(self.target, self.plain)

    def test_empty_directory_argument_is_not_the_current_directory(self):
        parent = "api/crates/parent/src/lib.rs"
        local = "api/crates/parent/src/local.rs"
        nested = "api/crates/parent/src/components/leaf"
        leaf_source = nested + "/src/lib.rs"
        (self.root / leaf_source).parent.mkdir(parents=True)
        for path in (leaf_source, local):
            self.write(path, self.plain)
        self.commit(leaf_source, local)
        self.packages["leaf"] = {
            "manifest_path": str(self.root / nested / "Cargo.toml"),
            "targets": [], "dependencies": [],
        }
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for value, expected in (
            ('""', set()), ('String::from("")', set()), ('concat!("", "")', set()),
            ('"."', {"api/crates/parent/child", nested}),
            ('"./"', {"api/crates/parent/child", nested}),
            ('"child/.."', {"api/crates/parent/child", nested}),
        ):
            with self.subTest(value=value):
                self.write(parent, f'fn f() {{ let _ = std::fs::read_dir({value}); }}\n')
                base = self.commit(parent)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(leaf_source, "// nested change\n")
                self.assertEqual(self.selection(base).full, bool(expected))
                self.write(leaf_source, self.plain)
                self.write(local, "// unrelated change\n")
                self.assertFalse(self.selection(base).full)
                self.write(local, self.plain)
