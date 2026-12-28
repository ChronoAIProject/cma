"""Package selection over committed and tracked working-tree inputs."""

import hashlib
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
        self.checkout = Checkout(self.root / ".agents/skills/verify")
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
        registry = self.checkout.api / "formal/product-inputs.json"
        registry.parent.mkdir(parents=True)
        registry.write_text(json.dumps({"shared_paths": [], "test_programs": [], "image_packages": {}}),
                            encoding="utf-8")
        self.base = self.commit(*sources.values(), registry.relative_to(self.root).as_posix())

    def write(self, path, contents):
        (self.root / path).write_text(contents, encoding="utf-8")

    def commit(self, *paths):
        self.checkout.git("add", "--", *paths)
        # A detached maintenance job can rewrite Git metadata between
        # snapshots. Limit the override to this synthetic commit.
        self.checkout.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                          "-c", "maintenance.auto=false",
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

    def test_declared_inputs_drive_selection(self):
        registry = self.checkout.api / "formal/product-inputs.json"
        inputs = {
            "shared_paths": [self.target], "image_packages": {"worker": ["child"]},
            "test_programs": [{"package": "reader", "callers": ["unrelated"]}],
        }
        path = registry.relative_to(self.root).as_posix()
        self.write(path, json.dumps(inputs))
        base = self.commit(path)
        self.write(self.target, "// shared fixture changed\n")
        self.assertTrue(self.selection(base).full)
        self.write(self.target, self.plain)
        self.write(self.reader, "// test program changed\n")
        self.assertEqual(self.selection(base).affected, ["reader", "unrelated"])

    def test_malformed_inputs_cannot_silently_narrow_selection(self):
        registry = self.checkout.api / "formal/product-inputs.json"
        inputs = json.loads(registry.read_text())
        for field, value in (
            ("shared_paths", self.target),
            ("shared_paths", ["../outside"]),
            ("shared_paths", [None]),
            ("image_packages", {"worker": "child"}),
            ("test_programs", [{"package": "reader", "callers": "unrelated"}]),
            ("test_programs", [{"package": "reader", "callers": ["unknown"]}]),
            ("build_programs", {"api/build.rs": {"code": {"api/build.rs": "0" * 64}, "reads": self.target}}),
            ("build_programs", {"api/build.rs": {"code": {}, "reads": []}}),
            ("build_programs", {"api/build.rs": {"code": {"api/build.rs": "x"}, "reads": []}}),
        ):
            with self.subTest(field=field, value=value):
                registry.write_text(json.dumps({**inputs, field: value}))
                base = self.commit(registry.relative_to(self.root).as_posix())
                self.write(self.target, "// shared fixture changed\n")
                with self.assertRaises(Refusal) as caught:
                    self.selection(base)
                self.assertEqual(caught.exception.code, "INPUT-FORMAT")
                self.assertIn(field, str(caught.exception))
        registry.write_text('{"shared_paths":["src"],"shared_paths":[],"test_programs":[],"image_packages":{}}')
        with self.assertRaises(Refusal) as caught:
            self.selection()
        self.assertEqual(caught.exception.code, "INPUT-FORMAT")

    def test_workspace_registry_edits_select_all_packages(self):
        for name in ("product-inputs.json", "models.json", "checks.json", "accepted.tsv"):
            path = "api/formal/" + name
            with self.subTest(path=path):
                base = self.base
                if name != "product-inputs.json":
                    self.write(path, "fixture\n")
                    base = self.commit(path)
                self.write(path, (self.root / path).read_text() + "\n")
                for committed in (False, True):
                    if committed:
                        self.commit(path)
                    selected = self.selection(base)
                    self.assertEqual(selected.paths, [path])
                    self.assertTrue(selected.full)
                    self.assertEqual(selected.crates, sorted(self.packages))
                    self.assertEqual(selected.affected, sorted(self.packages))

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
        registry = self.checkout.api / "formal/product-inputs.json"
        inputs = json.loads(registry.read_text(encoding="utf-8"))
        digest = hashlib.sha256((self.root / program).read_bytes()).hexdigest()
        inputs["build_programs"] = {program: {"code": {program: digest}, "reads": []}}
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

    def test_directory_reads_cover_literal_members_and_raw_constructors(self):
        source = "api/crates/parent/src/lib.rs"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        child = "api/crates/parent/child"
        for expression, expected in (
            ('"child"', {child}),
            ('"./child/."', {child}),
            ('r#String::from(".")', {child}),
            ('::std::string::String::r#from("child")', {child}),
            ('r#concat!("ch", "ild")', {child}),
            ('r#String::from("assets")', set()),
            ('"r#child"', set()),
            ('r#"r#child"#', set()),
        ):
            with self.subTest(expression=expression):
                self.write(source, f'fn f() {{ let _ = std::fs::read_dir({expression}); }}\n')
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(self.target, "// target edit\n")
                self.assertEqual(self.selection(base).full, bool(expected))
                self.write(self.target, self.plain)
                self.write(self.unrelated, "// independent edit\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.unrelated, self.plain)

    def assert_module_edits(self, base, related, unrelated):
        for path, full in [(path, True) for path in related] + [(path, False) for path in unrelated]:
            with self.subTest(edit=path):
                original = (self.root / path).read_text(encoding="utf-8")
                self.write(path, "// module selection fixture edit\n")
                try:
                    result = self.selection(base)
                finally:
                    self.write(path, original)
                self.assertEqual(result.paths, [path])
                self.assertEqual(result.full, full)
                owner = "unrelated" if path == self.unrelated else "child"
                packages = sorted(self.packages) if full else [owner]
                self.assertEqual(result.crates, packages)
                self.assertEqual(result.affected, packages)

    def test_conditional_inline_modules_keep_alternatives_and_default(self):
        parent = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child/src"
        variants = ("selected", "other", "normal")
        targets = [f"{child}/{variant}/fixture.rs" for variant in variants]
        for target in targets:
            (self.root / target).parent.mkdir()
            self.write(target, self.plain)
        extra = f"{child}/selected/extra.rs"
        self.write(extra, self.plain)
        self.write(parent, '#[path = "../child/src"]\n'
                   'mod outer {\n'
                   '    #[cfg_attr(unix, path = "selected")]\n'
                   '    #[cfg_attr(windows, cfg_attr(all(), path = "other"))]\n'
                   '    mod normal { mod fixture; }\n'
                   '}\n')
        base = self.commit(parent, extra, *targets)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        expected = set(targets) | {f"{child}/{variant}/fixture/mod.rs" for variant in variants}
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
        self.assert_module_edits(base, targets, (extra, self.unrelated))

    def test_conditional_inline_path_selects_the_module_file(self):
        parent = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child/src"
        extra = f"{child}/extra.rs"
        local = "api/crates/parent/src/outer/src/lib.rs"
        (self.root / local).parent.mkdir(parents=True)
        self.write(local, self.plain)
        self.write(extra, self.plain)
        self.commit(local, extra)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for identifier in ("path", "path /* directory */"):
            with self.subTest(attribute=identifier):
                self.write(parent, f'#[cfg_attr(unix, {identifier} = "../child")]\n'
                           'mod outer { mod src { mod lib; } }\n')
                base = self.commit(parent)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph),
                                     {self.target, f"{child}/lib/mod.rs"})
                self.assert_module_edits(base, (self.target,), (extra, self.unrelated))

    def test_nested_lib_and_main_module_paths_use_the_file_stem(self):
        parent = "api/crates/parent/src/lib.rs"
        directory = "api/crates/parent/src/sub"
        shadow = "api/crates/parent/src/child/src/lib.rs"
        (self.root / directory).mkdir()
        (self.root / shadow).parent.mkdir(parents=True)
        self.write(shadow, self.plain)
        self.write(parent, "mod sub { mod lib; mod main; }\n")
        sources = [f"{directory}/{name}.rs" for name in ("lib", "main")]
        for source in sources:
            # The filesystem must be able to traverse the components before "..".
            (self.root / source).with_suffix("").joinpath("inline").mkdir(parents=True)
            self.write(source, self.plain)
        (self.root / directory / "inline").mkdir()
        self.commit(parent, shadow, *sources)
        for source in sources:
            for target_root, levels in ((False, 4), (False, 3), (True, 3)):
                target = {"kind": ["bin"], "src_path": str(self.root / source)}
                self.packages["parent"]["targets"] = [target] if target_root else []
                self.write(source, f'mod inline {{ #[path = "{"../" * levels}child/src/lib.rs"] mod fixture; }}\n')
                base = self.commit(source)
                with self.subTest(source=source, target_root=target_root, levels=levels):
                    graph = Graph(self.checkout, self.packages, {"test_programs": []})
                    shared = target_root or levels == 4
                    for ref in (base, "HEAD", None):
                        self.assertEqual(literal_reads(self.checkout, ref, graph),
                                         {self.target} if shared else set())
                    self.assert_module_edits(base, (self.target,) if shared else (),
                                             (self.unrelated,) if shared else (self.target, self.unrelated))
                self.write(source, self.plain)
                self.commit(source)

    def test_nested_inline_path_keeps_manifest_base(self):
        parent = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child/src"
        extra = f"{child}/extra.rs"
        self.write(extra, self.plain)
        # Keep the selector's existing static concat! handling for module attributes.
        self.write(parent, 'mod outer {\n'
                   '    #[path = concat!(env!("CARGO_MANIFEST_DIR"), "/child/src")]\n'
                   '    mod inner { mod lib; }\n'
                   '}\n')
        base = self.commit(parent, extra)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, graph),
                             {self.target, f"{child}/lib/mod.rs"})
        self.assert_module_edits(base, (self.target,), (extra, self.unrelated))

    def test_module_reads_handle_raw_attributes_and_conditional_file_paths(self):
        source = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child/src"
        archived = child + "/crates/unrelated/src/lib.rs"
        (self.root / archived).parent.mkdir(parents=True)
        self.write(archived, self.plain)
        self.commit(archived)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for snippet, edit, expected in (
            ('#[r#path = "../child/src"] mod one { mod lib; }', self.target,
             {self.target, child + "/lib/mod.rs"}),
            ('#[path = "../child/src"] mod one { #[r#cfg_attr(all(), path = "lib.rs")] mod sub; }',
             self.target, {child}),
            ('#[r#cfg_attr(all(), r#path = "../child/src/crates/unrelated/src/lib.rs")] mod sub;',
             archived, {archived}),
            ('#[cfg_attr(all(), path = "../child/src/crates/unrelated/src/lib.rs")] mod sub;',
             archived, {archived}),
            ('#[path = "../child/src"] mod one { #[cfg_attr(all(), path = "crates/unrelated/src/lib.rs")] mod sub; }',
             archived, {child}),
        ):
            with self.subTest(snippet=snippet):
                self.write(source, snippet + "\n")
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(edit, "// shared input\n")
                self.assertTrue(self.selection(base).full)
                self.write(edit, self.plain)
                self.write(self.unrelated, "// independent input\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.unrelated, self.plain)

    def test_directory_alias_is_distinct_from_a_function_in_another_module(self):
        source = "api/crates/parent/src/lib.rs"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        child = "api/crates/parent/child"
        for caller, expected in (
            ('fn entries(_: &str) {} fn f() { entries("child"); }', set()),
            ('fn entries(_: &str) {} fn f() { sub::entries("child"); }', {child}),
            ('use sub::entries; fn f() { entries("child"); }', {child}),
            ('use sub::entries; struct H; impl H { fn entries(&self) {} } fn f() { entries("child"); }',
             {child}),
            ('use sub::entries; struct H; impl H { fn entries(&self) { let _ = entries("child"); } }',
             {child}),
            ('use sub::entries; trait L { fn entries(&self); } fn f() { entries("child"); }', {child}),
            ('use sub::*; struct H; impl H { fn entries(&self) {} } fn f() { entries("child"); }', {child}),
            ('use sub::entries; fn other() { fn entries(_: &str) {} } fn f() { entries("child"); }',
             {child}),
            ('fn entries(_: &str) {} fn f() { use sub::entries; entries("child"); }', {child}),
            ('fn entries(_: &str) {} fn f() { let entries = sub::entries; entries("child"); }', {child}),
            ('#[cfg(feature = "a")] use sub::entries; #[cfg(not(feature = "a"))] fn entries(_: &str) {} '
             'fn f() { entries("child"); }', {child}),
            ('mod caller { use super::sub::entries; struct H; impl H { fn entries(&self) {} } '
             'pub fn f() { entries("child"); } }', {child}),
            ('mod caller { pub fn entries(_: &str) {} pub fn f() { entries("child"); } }', set()),
            ('fn entries(_: &str) {} fn f() { std::fs::read_dir("child"); }', {child}),
        ):
            with self.subTest(caller=caller):
                self.write(source, 'mod sub { pub use std::fs::read_dir as entries; } ' + caller + "\n")
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(self.target, "// nested change\n")
                self.assertEqual(self.selection(base).full, bool(expected))
                self.write(self.target, self.plain)
                self.write(self.unrelated, "// unrelated change\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.unrelated, self.plain)

    def test_directory_alias_survives_macro_tokens_and_conditional_local_items(self):
        source = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        alias = 'mod source { pub use std::fs::read_dir as entries; } use source::*; '
        macro = (
            'use std::fs::read_dir as entries; '
            'macro_rules! call_only { ({ fn $ignored:ident() {} $call:expr; }) => { $call } } '
        )
        calls = [
            (
                macro + f'fn f() {{ let _ = call_only!{open_delimiter} '
                f'{{ fn entries() {{}} entries("child"); }} {close_delimiter}; }}',
                {child},
            )
            for open_delimiter, close_delimiter in ("()", "[]", "{}")
        ]
        calls.extend((
            (alias + 'fn entries(_: &str) {} fn f() { entries("child"); }', set()),
            (alias + '#[cfg(feature = "local")] fn entries(_: &str) {} '
             'fn f() { let _ = entries("child"); }', {child}),
        ))
        calls.append((
            'mod source { pub use std::fs::read_dir as entries; } fn entries(_: &str) {} '
            "struct Holder { f: fn(&'static str) -> std::io::Result<std::fs::ReadDir> } "
            'fn f() { let Holder { f: entries } = Holder { f: source::entries }; '
            'let _ = entries("child"); }',
            {child},
        ))
        for code, expected in calls:
            with self.subTest(code=code):
                self.write(source, code + "\n")
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(self.target, "// nested change\n")
                self.assertEqual(self.selection(base).full, bool(expected))
                self.write(self.target, self.plain)
                self.write(self.unrelated, "// unrelated change\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.unrelated, self.plain)

    def test_qualified_receivers_and_borrowed_directory_constructors(self):
        source = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for expression, expected in (
            ('let mut p = path::PathBuf::from("child"); p.push("src"); p.push("lib.rs")', {self.target}),
            ('let _ = (path::Path::new("child")).join("src/lib.rs")', {self.target}),
            ('let _ = std::path::Path::new("child").join(std::path::PathBuf::new().join("src/lib.rs"))',
             {self.target}),
            ('let _ = std::fs::read_dir(string::String::from("."))', {child}),
            ('let _ = std::fs::read_dir(&mut String::from("."))', {child}),
            ('let _ = std::fs::read_dir(&mut String::from("assets"))', set()),
            ('let _ = std::fs::read_dir(string::String::from(""))', set()),
            ('let _ = env!("CUSTOM_INPUT", "../child/src/lib.rs")', set()),
        ):
            with self.subTest(expression=expression):
                self.write(source, f'use std::{{path, string}}; fn f() {{ {expression}; }}\n')
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(self.target, "// input change\n")
                self.assertEqual(self.selection(base).full, bool(expected))
                self.write(self.target, self.plain)
                self.write(self.unrelated, "// unrelated change\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.unrelated, self.plain)

    def test_package_paths_without_directory_reads_do_not_expand_the_comparison(self):
        parent = "api/crates/parent/src/lib.rs"
        leaf = "api/crates/parent/src/component"
        nested = leaf + "/child"
        for directory in (leaf, nested):
            source = directory + "/src/lib.rs"
            (self.root / source).parent.mkdir(parents=True)
            self.write(source, self.plain)
            self.packages[directory] = {
                "manifest_path": str(self.root / directory / "Cargo.toml"),
                "targets": [], "dependencies": [],
            }
        self.commit(leaf + "/src/lib.rs", nested + "/src/lib.rs")
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        absolute = json.dumps(str(self.root / "api/crates/unrelated"))
        for reader, expression, edit in (
            (parent, 'concat!(env!("CARGO_MANIFEST_DIR"), "/child")', self.target),
            (parent, 'concat!(env!("CARGO_MANIFEST_DIR"), "/../unrelated")', self.unrelated),
            (parent, 'std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../unrelated")', self.unrelated),
            (parent, f'std::path::Path::new({absolute})', self.unrelated),
            (leaf + "/src/lib.rs", 'env!("CARGO_MANIFEST_DIR")', nested + "/src/lib.rs"),
        ):
            for listing in (False, True):
                with self.subTest(expression=expression, listing=listing):
                    value = f"std::fs::read_dir({expression})" if listing else expression
                    self.write(reader, f"use std::path::Path; fn f() {{ let _ = {value}; }}\n")
                    base = self.commit(reader)
                    for ref in (base, "HEAD", None):
                        self.assertEqual(bool(literal_reads(self.checkout, ref, graph)), listing)
                    self.write(edit, "// new content\n")
                    self.assertEqual(self.selection(base).full, listing)
                    self.write(edit, self.plain)
                    self.write(reader, self.plain)
                    self.commit(reader)

    def assert_literal_selection_cases(self, source, cases, *, extra_paths=()):
        (self.root / source).parent.mkdir(parents=True, exist_ok=True)
        registry = self.checkout.api / "formal/product-inputs.json"
        deployables = ".github/scripts/deployables.json"
        (self.root / deployables).parent.mkdir(parents=True)
        self.write(deployables, "{}\n")
        inputs = {"shared_paths": [], "test_programs": [],
                  "image_packages": {"app": ["reader"], "other": ["unrelated"], "parent": ["parent"]}}
        registry.write_text(json.dumps(inputs), encoding="utf-8")
        self.packages["reader"]["dependencies"] = [{
            "name": "child", "path": str((self.root / self.target).parents[1]),
        }]
        for path in extra_paths:
            self.write(path, self.plain)
        self.commit(registry.relative_to(self.root).as_posix(), deployables, *extra_paths)

        graph = Graph(self.checkout, self.packages, inputs)
        full = (True, ["child", "parent", "reader", "unrelated"],
                ["child", "parent", "reader", "unrelated"], ["app", "other", "parent"])
        child_only = (False, ["child"], ["child", "reader"], ["app"])
        other_only = (False, ["unrelated"], ["unrelated"], ["other"])
        for snippet, reads, related in cases:
            with self.subTest(snippet=snippet):
                self.write(source, snippet + "\n")
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), reads)
                edits = [(self.unrelated, other_only)]
                if related is not None:
                    edits.append((related, full))
                if related != self.target:
                    edits.append((self.target, child_only))
                for edit, expected in edits:
                    self.write(edit, "// edited input\n")
                    selected = self.selection(base)
                    self.assertEqual(selected.paths, [edit])
                    self.assertEqual((selected.full, selected.crates, selected.affected, selected.images),
                                     expected)
                    self.write(edit, self.plain)

    def test_appended_indexed_quoted_and_nested_shell_assignments(self):
        script = "api/crates/parent/tests/fixture.sh"
        spaced = "api/crates/parent/child/src/two words.rs"
        self.assert_literal_selection_cases(script, (
            ('FILE+="../child/src/lib.rs"\ncat "$FILE"', {self.target}, self.target),
            ('arr[0]="../child/src/lib.rs"\ncat "${arr[0]}"', {self.target}, self.target),
            ('env "FILE=../child/src/lib.rs" sh -c \'cat "$FILE"\'', {self.target}, self.target),
            ('ARG="--from-file=../child/src/lib.rs"\ndiff "$ARG" other.rs', {self.target}, self.target),
            ('FILE+="child/src/two words.rs"\ncat "$FILE"', {spaced}, spaced),
        ), extra_paths=(spaced,))

    def test_attached_grep_pattern_file_requires_a_grep_option(self):
        script = "api/crates/parent/tests/fixture.sh"
        spaced = "api/crates/parent/child/src/two words.rs"
        self.assert_literal_selection_cases(script, (
            ("grep -f../child/src/lib.rs other.rs", {self.target}, self.target),
            ('grep -f"child/src/two words.rs" other.rs', {spaced}, spaced),
            ("printf x | grep -f../child/src/lib.rs", {self.target}, self.target),
            ("grep -z../child/src/lib.rs other.rs", set(), None),
            ("example -f../child/src/lib.rs other.rs", set(), None),
            ("grep -- -f../child/src/lib.rs", set(), None),
        ), extra_paths=(spaced,))

    def test_shell_examples_and_exact_spaced_filenames_in_comments(self):
        source = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child/src/"
        spaced = child + "two words.rs"
        tick = child + "two `quoted` words.rs"
        numbered = self.target + " --number"
        example = child + "example.rs"
        option_like = child + "lib.rs --copy.rs"
        self.assert_literal_selection_cases(source, (
            (f"// Copy `/opt/my work/{spaced}` first.", {spaced}, spaced),
            (f"// Copy ``/opt/my work/{tick}`` first.", {tick}, tick),
            (f'// Copy "/opt/my work/{spaced}" first.', {spaced}, spaced),
            (f"// Copy '/opt/my work/{spaced}' first.", {spaced}, spaced),
            (f"// `{example} --number`", {example}, example),
            (f"// Fixture `{numbered}`.", {numbered}, None),
            (f"// Fixture `{option_like}`.", {option_like}, option_like),
            ("// Example `grep -f../child/src/lib.rs other.rs`.", {self.target}, self.target),
        ), extra_paths=(spaced, tick, numbered, example, option_like))

    def test_comment_and_include_inside_an_executable_doctest(self):
        source = "api/crates/parent/src/lib.rs"
        example = '/// ```no_run\n/// // See ../child/src/lib.rs\n/// {}\n/// ```\npub fn e() {{}}'
        self.assert_literal_selection_cases(source, (
            (example.format("let _ = 1;"), set(), None),
            (example.format('let _ = include_str!("../child/src/lib.rs");'),
             {self.target}, self.target),
        ))

    def test_directory_reads_keep_workspace_and_source_relative_paths(self):
        source = "api/crates/parent/src/lib.rs"
        child_src = "api/crates/parent/child/src"
        spaced = child_src + "/lib.rs copy/src"
        backslash = child_src + r"/one\slash/src"
        for directory in (spaced, backslash):
            target = directory + "/lib.rs"
            (self.root / directory).mkdir(parents=True)
            self.write(target, self.plain)
            self.commit(target)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for expression, directory, near in (
            (json.dumps(child_src), child_src, self.unrelated),
            (f'::std::string::r#String::r#from("./{child_src.removeprefix("api/")}/.")', child_src, self.unrelated),
            ('"../child/src"', child_src, self.unrelated),
            ('"../../../parent/child/src"', child_src, self.unrelated),
            (json.dumps(spaced), spaced, self.target),
            (json.dumps(backslash.removeprefix("api/")), backslash, self.target),
        ):
            with self.subTest(expression=expression):
                self.write(source, f'fn f() {{ let _ = std::fs::read_dir({expression}); }}\n')
                base = self.commit(source)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), {directory})
                target = directory + "/lib.rs"
                self.write(target, "// shared edit\n")
                self.assertTrue(self.selection(base).full)
                self.write(target, self.plain)
                self.write(near, "// unrelated edit\n")
                self.assertFalse(self.selection(base).full)
                self.write(near, self.plain)

    def test_conditional_module_under_a_foreign_package_root_is_shared(self):
        reader = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for path in ('"../child"', 'concat!(env!("CARGO_MANIFEST_DIR"), "/child")'):
            self.write(reader, f'''#[path = {path}]
mod imported {{
    #[cfg_attr(all(), path = "src/lib.rs")]
    mod fixture;
}}
''')
            base = self.commit(reader)
            with self.subTest(path=path):
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), {child})
                self.write(self.target, "// changed module source\n")
                self.assertTrue(self.selection(base).full)
                self.write(self.target, self.plain)
                self.write(self.unrelated, "// unrelated source edit\n")
                self.assertFalse(self.selection(base).full)
                self.write(self.unrelated, self.plain)

    def test_borrowed_modules_follow_nested_files_in_each_view(self):
        reader = "api/crates/parent/src/lib.rs"
        directory = "api/crates/parent/child/src"
        for root, declaration, module, subdir in (
            ("sub/mod.rs", 'mod sub;', "sub", "sub/"),
            ("folder.rs", 'mod folder;', "folder", "folder/"),
            ("other.rs", '#[path = "other.rs"] mod external;', "other", ""),
        ):
            with self.subTest(module=module):
                borrowed = f"{directory}/{root}"
                inner = f"{directory}/{subdir}inner.rs"
                leaf = f"{directory}/{subdir}inner/leaf.rs"
                extra = f"{directory}/{subdir}extra.rs"
                self.write(reader, f'#[path = "../child/src"] mod one {{ {declaration} }}\n')
                for path in (borrowed, inner, leaf, extra):
                    (self.root / path).parent.mkdir(parents=True, exist_ok=True)
                    self.write(path, self.plain)
                base = self.commit(reader, borrowed, inner, leaf, extra)
                self.assert_module_edits(base, (), (inner, leaf, extra))
                self.write(borrowed, "pub mod inner;\n")
                self.write(inner, "mod leaf;\n")
                graph = Graph(self.checkout, self.packages, {"test_programs": []})
                self.assertNotIn(inner, literal_reads(self.checkout, base, graph))
                working_reads = literal_reads(self.checkout, None, graph)
                base = self.commit(borrowed, inner)
                self.assertIn(leaf, working_reads)
                for ref in (base, "HEAD", None):
                    reads = literal_reads(self.checkout, ref, graph)
                    self.assertTrue({borrowed, inner, leaf} <= reads)
                    self.assertNotIn(extra, reads)
                self.assert_module_edits(base, (leaf,), (extra, self.unrelated))

    def test_conditional_borrowed_modules_follow_paths_outside_directory(self):
        reader = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child"
        conditional = f"{child}/src/shelf/relocated.rs"
        default = f"{child}/src/borrowed.rs"
        first = f"{child}/tests/first.rs"
        second = f"{child}/tests/second.rs"
        extra = f"{child}/tests/extra.rs"
        for path in (conditional, default, first, second, extra):
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            self.write(path, self.plain)
        self.write(reader, '#[path = "../child/src"] mod one {\n'
                   '    #[r#cfg_attr(unix, r#path = r"shelf/relocated.rs")] mod borrowed;\n'
                   '}\n')
        self.write(conditional, '#[r#path = r"../../tests/first.rs"] mod first;\n')
        self.write(default, '#[r#path = r"../tests/second.rs"] mod second;\n')
        base = self.commit(reader, conditional, default, first, second, extra)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, graph), {f"{child}/src", first, second})
        self.assert_module_edits(base, (first, second), (extra, self.unrelated))

    def test_borrowed_modules_follow_unowned_checkout_files(self):
        reader = "api/crates/parent/src/lib.rs"
        borrowed = "api/crates/parent/child/src/borrowed.rs"
        bridge = "api/support/bridge.rs"
        (self.root / bridge).parent.mkdir()
        self.write(reader, '#[path = "../child/src/borrowed.rs"] mod borrowed;\n')
        self.write(borrowed, '#[path = "../../../../support/bridge.rs"] mod bridge;\n')
        self.write(bridge, '#[path = "../crates/parent/child/src/lib.rs"] mod leaf;\n')
        base = self.commit(reader, borrowed, bridge)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, graph), {borrowed, self.target})
        self.assert_module_edits(base, (self.target,), (self.unrelated,))

    def test_borrowed_module_symlinks_expand_selection_in_every_view(self):
        reader = "api/crates/parent/src/lib.rs"
        source = "api/crates/parent/child/src"
        (self.root / f"{source}/real").mkdir()
        borrowed = f"{source}/real/borrowed.rs"
        leaf = f"{source}/real/inner.rs"
        self.write(borrowed, "mod inner;\n")
        self.write(leaf, self.plain)
        (self.root / f"{source}/file.rs").symlink_to("real/borrowed.rs")
        (self.root / f"{source}/directory").symlink_to("real", target_is_directory=True)
        self.commit(borrowed, leaf, f"{source}/file.rs", f"{source}/directory")
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for path in ("file.rs", "directory/borrowed.rs"):
            with self.subTest(path=path):
                self.write(reader, f'#[path = "../child/src/{path}"] mod borrowed;\n')
                base = self.commit(reader)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), {"api/crates"})
                self.assert_module_edits(base, (leaf,), ())

    def test_literal_doc_attributes_scan_only_rust_examples(self):
        source = "api/crates/parent/src/lib.rs"
        include = 'let _ = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/child/src/lib.rs"));'
        markdown = f"\n```no_run\n{include}\n```\n"
        self.assert_literal_selection_cases(source, (
            (f'#![doc = r#"{markdown}"#]', {self.target}, self.target),
            (f'#[doc = {json.dumps(markdown)}]\npub fn example() {{}}', {self.target}, self.target),
            (f'#![doc = r#"{markdown.replace("no_run", "text")}"#]', set(), None),
            ('#![doc = r#"\n```no_run\n// See ../child/src/lib.rs\n```\n"#]', set(), None),
        ))

    def test_adjacent_literal_doc_attributes_form_a_doctest(self):
        source = "api/crates/parent/src/lib.rs"
        include = 'let _ = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/child/src/lib.rs"));'
        lines = ("```no_run", include, "```")
        opening, example, closing = (f"#[doc = {json.dumps(line)}]" for line in lines)
        attributes = "\n".join((opening, example, closing))
        commented = "\n".join(f"// {attribute}" for attribute in attributes.splitlines())
        item = "pub fn example() {}"
        self.assert_literal_selection_cases(source, (
            (f"{attributes}\n{item}", {self.target}, self.target),
            (f"{opening}\npub fn unrelated() {{}}\n{example}\n{closing}\n{item}", set(), None),
            (f"{commented}\n/*\n{attributes}\n*/\n{item}", set(), None),
        ))

    def test_unconditional_cfg_attr_literal_doc_scans_only_rust_examples(self):
        source = "api/crates/parent/src/lib.rs"
        include = 'let _ = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/child/src/lib.rs"));'
        markdown = f"```no_run\n{include}\n```"
        commented = f"```no_run\n// {include}\n```"
        item = "pub fn example() {}"
        self.assert_literal_selection_cases(source, (
            (f"#[cfg_attr(all(), doc = {json.dumps(markdown)})]\n{item}", {self.target}, self.target),
            (f'#![cfg_attr(all(), doc = r#"{markdown}"#,)]', {self.target}, self.target),
            (f"#[cfg_attr(all(), doc = {json.dumps(commented)})]\n{item}", set(), None),
            (f"#[cfg_attr(any(), doc = {json.dumps(markdown)})]\n{item}", set(), None),
        ))

    def test_hidden_blank_line_keeps_the_exact_doctest_include(self):
        source = "api/crates/parent/src/lib.rs"
        example = ('/// ```no_run\n'
                   '/// let _ = include_str!(\n'
                   '/// #\n'
                   '///     "../child/src/lib.rs"\n'
                   '/// );\n'
                   '/// ```\npub fn example() {}')
        self.assert_literal_selection_cases(source, ((example, {self.target}, self.target),))

    def test_declared_targets_control_src_lib_and_main_inline_base(self):
        parent_lib = "api/crates/parent/src/lib.rs"
        parent_main = "api/crates/parent/src/main.rs"
        custom_entry = "api/crates/parent/src/entry.rs"
        for path in (parent_main, custom_entry):
            self.write(path, self.plain)
        self.commit(parent_main, custom_entry)
        cases = (
            (custom_entry, custom_entry, 2, True),
            (custom_entry, parent_lib, 3, True),
            (custom_entry, parent_lib, 2, False),
            (parent_lib, parent_main, 3, True),
            (parent_lib, parent_main, 2, False),
        )
        for target_path, source, levels, shared in cases:
            self.packages["parent"]["targets"] = [{"kind": ["lib"], "src_path": str(self.root / target_path)}]
            self.write(source, f'mod inline {{ #[path = "{"../" * levels}child/src/lib.rs"] mod fixture; }}\n')
            base = self.commit(source)
            with self.subTest(target=target_path, source=source, levels=levels):
                graph = Graph(self.checkout, self.packages, {"test_programs": []})
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph),
                                     {self.target} if shared else set())
                self.assert_module_edits(base, (self.target,) if shared else (),
                                         (self.unrelated,) if shared else (self.target, self.unrelated))
            self.write(source, self.plain)
            self.commit(source)

    def test_unresolved_module_path_attributes_fail_closed(self):
        parent = "api/crates/parent/src/lib.rs"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for snippet, expected in (
            ('#[path = unknown_path_macro!()] mod fixture;', {"api/crates"}),
            ('#[cfg_attr(unix, path = unknown_path_macro!())] mod fixture;', {"api/crates"}),
            ('#[path = unknown_path_macro!()] mod one { mod lib; }', {"api/crates"}),
            ('#[cfg_attr(unix, path = unknown_path_macro!())] mod one { mod lib; }', {"api/crates"}),
            ('#[path = "../child/src"] mod one { #[path = unknown_path_macro!()] mod sub; }', {"api/crates"}),
            ('#[path = "../child/src/lib.rs"] #[cfg_attr(unix, path = unknown_path_macro!())] mod fixture;',
             {"api/crates"}),
            ('#[path = unknown_path_macro!()] mod one { pub fn local_only() {} }', set()),
        ):
            with self.subTest(snippet=snippet):
                self.write(parent, snippet + "\n")
                base = self.commit(parent)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                related = (self.target, self.unrelated) if expected else ()
                unrelated = () if expected else (self.target, self.unrelated)
                self.assert_module_edits(base, related, unrelated)

    def test_conditional_file_paths_under_non_source_inline_prefixes(self):
        parent = "api/crates/parent/src/lib.rs"
        extra = "api/crates/parent/child/src/extra.rs"
        self.write(extra, self.plain)
        self.commit(extra)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for snippet, related, unrelated in (
            ('#[path = ".."] mod one { #[cfg_attr(all(), path = "child/src/lib.rs")] mod fixture; }',
             self.target, (extra, self.unrelated)),
            ('#[path = "../.."] mod one { #[cfg_attr(all(), path = "unrelated/src/lib.rs")] mod fixture; }',
             self.unrelated, (self.target, extra)),
            ('#[path = concat!(env!("CARGO_MANIFEST_DIR"))] mod one '
             '{ #[cfg_attr(all(), path = "child/src/lib.rs")] mod fixture; }',
             self.target, (extra, self.unrelated)),
            ('#[path = "../child/src/.."] mod one { #[cfg_attr(all(), path = "src/lib.rs")] mod fixture; }',
             self.target, (extra, self.unrelated)),
        ):
            with self.subTest(snippet=snippet):
                self.write(parent, snippet + "\n")
                base = self.commit(parent)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), {related})
                self.assert_module_edits(base, (related,), unrelated)

    def test_conditional_module_paths_keep_defaults_without_an_explicit_prefix(self):
        parent = "api/crates/parent/src/lib.rs"
        module_file = "api/crates/parent/src/inline.rs"
        nested = "api/crates/parent/src/inline"
        default_file = f"{nested}/src/lib.rs"
        alternate_file = f"{nested}/src/alternative.rs"
        ordinary_entry = f"{nested}/src/mod.rs"
        default_inline = f"{nested}/src/default/lib.rs"
        alternate_inline = f"{nested}/src/alternate/lib.rs"
        nested_files = (default_file, alternate_file, ordinary_entry, default_inline, alternate_inline)
        for path in nested_files:
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            self.write(path, self.plain)
        self.write(module_file, self.plain)
        self.commit(module_file, *nested_files)
        self.packages["parent"]["targets"] = [{"kind": ["lib"], "src_path": str(self.root / parent)}]
        self.packages["nested"] = {
            "manifest_path": str(self.root / nested / "Cargo.toml"),
            "targets": [{"kind": ["lib"], "src_path": str(self.root / default_file)}],
            "dependencies": [],
        }
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        cases = (
            (parent, 'mod inline { mod src { #[cfg_attr(unix, path = "alternative.rs")] mod lib; } }',
             {alternate_file, default_file, f"{nested}/src/lib/mod.rs"}, (alternate_file, default_file)),
            (parent, 'mod inline { mod src { #[cfg_attr(unix, path = "alternate")] mod default { mod lib; } } }',
             {alternate_inline, default_inline, f"{nested}/src/default/lib/mod.rs",
              f"{nested}/src/alternate/lib/mod.rs"}, (alternate_inline, default_inline)),
            (module_file, '#[cfg_attr(unix, path = "inline/src/alternative.rs")] mod src;',
             {alternate_file, ordinary_entry, f"{nested}/src.rs"}, (alternate_file, ordinary_entry)),
        )
        for source, snippet, expected, related in cases:
            with self.subTest(snippet=snippet):
                if source == module_file:
                    self.write(parent, "mod inline;\n")
                    self.commit(parent)
                self.write(source, snippet + "\n")
                base = self.commit(source)
                try:
                    for ref in (base, "HEAD", None):
                        self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                    self.assert_module_edits(base, related, (self.target, self.unrelated))
                finally:
                    self.write(source, self.plain)
                    self.commit(source)

    def test_module_path_link_inside_reader_is_shared_in_every_view(self):
        reader = "api/crates/parent/src/lib.rs"
        link = "api/crates/parent/src/borrowed.rs"
        (self.root / link).symlink_to("../child/src/lib.rs")
        self.write(reader, '#[path = "borrowed.rs"] mod borrowed;\n')
        base = self.commit(reader, link)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, graph), {"api/crates"})
        self.assert_module_edits(base, (self.target,), ())

    def test_module_path_checks_links_before_parent_components(self):
        reader = "api/crates/parent/src/lib.rs"
        source = "api/crates/parent/child/src"
        nested = f"{source}/real/nested"
        alias = f"{source}/alias"
        borrowed = f"{source}/real/borrowed.rs"
        leaf = f"{source}/real/inner.rs"
        (self.root / nested).mkdir(parents=True)
        (self.root / alias).symlink_to("real/nested", target_is_directory=True)
        self.write(f"{nested}/keep", self.plain)
        self.write(borrowed, "mod inner;\n")
        self.write(leaf, self.plain)
        self.write(reader, '#[path = "../child/src/alias/../borrowed.rs"] mod borrowed;\n')
        base = self.commit(reader, f"{nested}/keep", alias, borrowed, leaf)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for ref in (base, "HEAD", None):
            self.assertEqual(literal_reads(self.checkout, ref, graph), {"api/crates"})
        self.assert_module_edits(base, (borrowed, leaf), ())

    def test_qualified_paths_and_borrowed_arguments(self):
        parent = "api/crates/parent/src/lib.rs"
        child = {"api/crates/parent/child"}
        self.assert_literal_selection_cases(parent, (
            ('use std::path; fn f() { let _ = std::fs::read_dir(self::path::Path::new(".")); }',
             child, self.target),
            ('use std::string; fn f() { let _ = std::fs::read_dir(self::string::String::from(".")); }',
             child, self.target),
            ('fn f() { let _ = std::fs::read_dir(std::prelude::v1::String::from(".")); }',
             child, self.target),
            ('use std::path; fn f() { let _ = (self::path::Path::new("child")).join("src/lib.rs"); }',
             {self.target}, self.target),
            ('use std::path; fn f() { let mut p = self::path::PathBuf::from("child"); '
             'p.push("src"); p.push("lib.rs"); }', {self.target}, self.target),
            ('fn f() { let _ = std::path::Path::new("child").join(&mut String::from("src/lib.rs")); }',
             {self.target}, self.target),
            ('fn f() { let _ = std::path::Path::new("child")'
             '.join(&mut std::path::PathBuf::from("src/lib.rs")); }', {self.target}, self.target),
            ('fn f() { let _ = std::fs::read_dir(std::path::Path::new(&mut String::from("."))); }',
             child, self.target),
            ('fn f() { let _ = std::path::Path::new("child").join(&&"src/lib.rs"); }',
             {self.target}, self.target),
            ('use std::path; fn f() { let _ = (&path::Path::new("child")).join("src/lib.rs"); }',
             {self.target}, self.target),
            ('use std::path; fn f() { let _ = (&mut path::PathBuf::from("child")).join("src/lib.rs"); }',
             {self.target}, self.target),
            ('fn f() { let _ = std::path::Path::new("local").join(&&"src/lib.rs"); }', set(), None),
        ))

    def test_worktree_module_does_not_open_source_below_a_gitlink(self):
        from unittest.mock import patch

        parent = "api/crates/parent/src/lib.rs"
        gitlink = "api/crates/parent/child/src/dependency"
        borrowed = self.root / gitlink / "borrowed.rs"
        borrowed.parent.mkdir()
        self.checkout.git("update-index", "--add", "--cacheinfo",
                          f"160000,{self.base},{gitlink}")
        base = self.commit(parent)
        borrowed.write_text("mod inner;\n", encoding="utf-8")
        self.write(parent, '#[path = "../child/src/dependency/borrowed.rs"] mod borrowed;\n')
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        read_bytes = Path.read_bytes

        def guarded_read(path):
            if path == borrowed:
                self.fail("Module scanner opened source below a gitlink")
            return read_bytes(path)

        self.assertEqual(literal_reads(self.checkout, base, graph), set())
        self.assertEqual(literal_reads(self.checkout, "HEAD", graph), set())
        with patch.object(Path, "read_bytes", guarded_read):
            self.assertEqual(literal_reads(self.checkout, None, graph), {"api/crates"})
        self.write(self.target, "// changed input\n")
        selected = self.selection(base)
        self.assertEqual(selected.paths, [self.target, parent])
        self.assertEqual(selected.crates, sorted(self.packages))
        self.assertTrue(selected.full)
        self.assertEqual(selected.reason, "shared or unowned input")

    def test_worktree_module_checks_gitlink_before_parent_components(self):
        parent = "api/crates/parent/src/lib.rs"
        gitlink = "api/crates/parent/src/dependency"
        (self.root / gitlink).mkdir()
        self.checkout.git("update-index", "--add", "--cacheinfo",
                          f"160000,{self.base},{gitlink}")
        base = self.commit(parent)
        self.write(parent, '#[path = "dependency/../../child/src/lib.rs"] mod borrowed;\n')
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        self.assertEqual(literal_reads(self.checkout, base, graph), set())
        self.assertEqual(literal_reads(self.checkout, "HEAD", graph), set())
        self.assertEqual(literal_reads(self.checkout, None, graph), {"api/crates"})
        self.write(self.unrelated, "// changed input\n")
        selected = self.selection(base)
        self.assertEqual(selected.paths, [parent, self.unrelated])
        self.assertEqual(selected.crates, sorted(self.packages))
        self.assertTrue(selected.full)
        self.assertEqual(selected.reason, "shared or unowned input")

    def test_module_checks_symlink_before_discarding_checkout_escape(self):
        parent = "api/crates/parent/src/lib.rs"
        link = "api/crates/parent/src/deep"
        target = "api/crates/parent/child/src/real/step"
        (self.root / target).mkdir(parents=True)
        self.write(f"{target}/keep", self.plain)
        (self.root / link).symlink_to("../child/src/real/step", target_is_directory=True)
        raw = "deep/../../../../../../crates/parent/child/src/lib.rs"
        self.assertEqual((self.root / parent).parent.joinpath(raw).resolve(), self.root / self.target)
        self.write(parent, f'#[path = "{raw}"] mod borrowed;\n')
        base = self.commit(parent, f"{target}/keep", link)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        for ref in (base, "HEAD", None):
            with self.subTest(ref=ref):
                self.assertEqual(literal_reads(self.checkout, ref, graph), {"api/crates"})
        self.assert_module_edits(base, (self.target,), ())

    def test_local_functions_in_blocks_and_after_empty_macros(self):
        reader = "api/crates/parent/src/lib.rs"
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        child = "api/crates/parent/child"
        local = "mod source { pub use std::fs::read_dir as entries; } fn entries(_: &str) {} "
        alias = "use std::fs::read_dir as entries; "
        unit = "macro_rules! quiet { () => { () } } "
        import_reader = "macro_rules! quiet { () => { use source::entries; } } "
        call = 'fn run() { quiet!(); entries("child"); }'
        for code, expected in (
            (local + unit + call, set()),
            (local + import_reader + call, {child}),
            (local + unit + import_reader + call, {child}),
            (local + import_reader + "#[cfg(feature = \"local\")] " + unit + call, {child}),
            (local + unit + 'fn run() { source::quiet!(); entries("child"); }', {child}),
            (local + unit + 'fn run() { ' + import_reader + 'quiet!(); entries("child"); }', {child}),
            (alias + 'fn run() { if true { fn entries(_: &str) {} entries("child"); } }', set()),
            (alias + 'fn run() { if false { fn entries(_: &str) {} } entries("child"); }', {child}),
            (alias + 'fn run() { if true { #[cfg(test)] fn entries(_: &str) {} entries("child"); } }',
             {child}),
            (alias + 'fn run() { if true { struct X; impl X { fn entries() {} } entries("child"); } }',
             {child}),
        ):
            with self.subTest(code=code):
                self.write(reader, code + "\n")
                base = self.commit(reader)
                for ref in (base, "HEAD", None):
                    self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                self.write(self.target, "// edit under the child directory\n")
                try:
                    self.assertEqual(self.selection(base).full, bool(expected))
                finally:
                    self.write(self.target, self.plain)

    def test_named_foreign_module_root_spelling_keeps_selection_in_each_view(self):
        reader = "api/crates/parent/src/lib.rs"
        child = "api/crates/parent/child"
        nearby = f"{child}/src/extra.rs"
        self.write(nearby, self.plain)
        self.commit(nearby)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        spellings = (
            '"../child"',
            'concat!(env!("CARGO_MANIFEST_DIR"), "/child")',
            json.dumps(str(self.root / child)),
        )
        for view in ("base", "head", "staged", "working"):
            for spelling in spellings:
                with self.subTest(view=view, spelling=spelling):
                    clean = self.checkout.revision("HEAD")
                    self.write(reader, f'''#[path = {spelling}]
mod imported {{
    #[cfg_attr(all(), path = "src/lib.rs")]
    mod fixture;
}}
''')
                    try:
                        base = clean
                        if view == "staged":
                            self.checkout.git("add", "--", reader)
                            staged = self.checkout.git("write-tree").stdout.strip()
                            self.write(reader, self.plain)
                        elif view in ("base", "head"):
                            declared = self.commit(reader)
                            self.write(reader, self.plain)
                            if view == "base":
                                base = declared
                                self.commit(reader)
                            staged = self.checkout.git("write-tree").stdout.strip()
                        else:
                            staged = clean
                        active = {view, "staged"} if view == "head" else {view}
                        for name, revision in zip(("base", "head", "staged", "working"),
                                                  (base, "HEAD", staged, None)):
                            self.assertEqual(literal_reads(self.checkout, revision, graph),
                                             {child} if name in active else set())
                        for edit, owner in ((self.target, "child"), (nearby, "child"),
                                            (self.unrelated, "unrelated")):
                            with self.subTest(edit=edit):
                                self.write(edit, "// changed module fixture\n")
                                try:
                                    selection = self.selection(base)
                                finally:
                                    self.write(edit, self.plain)
                                reader_changed = view in {"base", "working"}
                                expected_paths = {edit, reader} if reader_changed else {edit}
                                narrow = {owner, "parent"} if reader_changed else {owner}
                                full = view != "staged" and owner == "child"
                                packages = sorted(self.packages if full else narrow)
                                self.assertEqual(selection.paths, sorted(expected_paths))
                                self.assertEqual(selection.full, full)
                                self.assertEqual(selection.crates, packages)
                                self.assertEqual(selection.affected, packages)
                                self.assertEqual(selection.reason,
                                                 "shared or unowned input" if full else "package sources")
                    finally:
                        self.write(reader, self.plain)
                        if view == "head":
                            self.commit(reader)
                        elif view == "staged":
                            self.checkout.git("add", "--", reader)
                        self.assertEqual(self.checkout.git("status", "--porcelain").stdout, "")

    def test_module_checks_links_after_checkout_reentry(self):
        from unittest.mock import patch

        reader = "api/crates/parent/src/lib.rs"
        source = "api/crates/parent/child/src"
        real = f"{source}/real"
        alias = f"{source}/alias"
        gitlink = f"{source}/dependency"
        guarded_source = self.root / gitlink / "borrowed.rs"
        (self.root / real).mkdir()
        self.write(f"{real}/keep", self.plain)
        (self.root / alias).symlink_to("real", target_is_directory=True)
        guarded_source.parent.mkdir()
        guarded_source.write_text("mod inner;\n", encoding="utf-8")
        self.checkout.git("update-index", "--add", "--cacheinfo", f"160000,{self.base},{gitlink}")
        self.commit(f"{real}/keep", alias)
        graph = Graph(self.checkout, self.packages, {"test_programs": []})
        original_read = Path.read_bytes

        def reject_gitlink_read(path):
            if path == guarded_source:
                self.fail("Module scanner opened source below a gitlink after checkout re-entry")
            return original_read(path)

        routes = (
            '"../../../../../' + self.root.name + '/',
            '"' + self.root.as_posix() + '/../' + self.root.name + '/',
        )
        for route in routes:
            for suffix, expected in (("lib.rs", {self.target}),
                                     ("alias/../lib.rs", {"api/crates"}),
                                     ("dependency/borrowed.rs", {"api/crates"})):
                with self.subTest(route=route, suffix=suffix):
                    self.write(reader, f'#[path = {route}{source}/{suffix}"] mod borrowed;\n')
                    base = self.commit(reader)
                    staged = self.checkout.git("write-tree").stdout.strip()
                    with patch.object(Path, "read_bytes", reject_gitlink_read):
                        for ref in (base, "HEAD", staged, None):
                            self.assertEqual(literal_reads(self.checkout, ref, graph), expected)
                    unrelated = (self.unrelated,) if expected == {self.target} else ()
                    self.assert_module_edits(base, (self.target,), unrelated)
