"""Retain coverage of the shared Rust source graph after inventory retirement."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from ci_tracks.syntax import RUST, parse
from effective_config_scope import test_files


class SourceScopeTests(unittest.TestCase):
    def classify(self, files, crate_name="cma"):
        with TemporaryDirectory() as directory:
            crates = Path(directory) / "api/crates"
            crate = crates / crate_name
            trees = {}
            for name, content in files.items():
                path = crate / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
                if path.suffix == ".rs":
                    trees[path.resolve()] = parse(content, RUST)
            return {path.relative_to(crate.resolve()).as_posix()
                    for path in test_files(trees, crates)}

    def test_external_test_modules_and_includes_inherit_cfg(self):
        files = {
            "src/main.rs": "#[cfg(all(test, unix))] mod fixture;",
            "src/fixture.rs": 'mod data; mod nested { include!("included.rs"); }',
            "src/fixture/data.rs": "fn read() {}",
            "src/included.rs": "fn read() {}",
        }
        self.assertEqual(self.classify(files),
                         {"src/fixture.rs", "src/fixture/data.rs", "src/included.rs"})

    def test_custom_binary_remains_runtime(self):
        files = {
            "Cargo.toml": '[[bin]]\nname = "tool"\npath = "tool.rs"\n',
            "src/lib.rs": '#[cfg(test)] #[path = "../tool.rs"] mod tool;',
            "tool.rs": "fn main() {}",
        }
        self.assertNotIn("tool.rs", self.classify(files))

    def test_reviewed_fixture_binary_requires_test_only_reachability(self):
        root = Path(__file__).resolve().parents[3]
        manifest = (root / "api/crates/cmaeg/Cargo.toml").read_text()
        for fixture in ("tests/support/media_probe.rs", "tests/admission_fixture/fixture.rs"):
            with self.subTest(fixture=fixture):
                files = {"Cargo.toml": manifest, fixture: "fn main() {}"}
                self.assertIn(fixture, self.classify(files, "cmaeg"))
                files["src/main.rs"] = f'#[path = "../{fixture}"] mod probe;'
                self.assertNotIn(fixture, self.classify(files, "cmaeg"))

    def test_cfg_that_can_run_in_production_remains_runtime(self):
        files = {
            "src/lib.rs": '#[cfg(any(test, feature = "feature"))] mod checks;',
            "src/checks.rs": "fn read() {}",
        }
        self.assertNotIn("src/checks.rs", self.classify(files))

    def test_production_reference_reopens_test_scope(self):
        files = {
            "src/lib.rs": '#[cfg(test)] #[path = "reader.rs"] mod tests;',
            "src/reader.rs": "fn read() {}",
        }
        self.assertIn("src/reader.rs", self.classify(files))
        for reference in (
            '#[cfg_attr(not(test), path = "reader.rs")] mod runtime;',
            '#[cfg(not(test))] mod runtime { include!(concat!("reader", ".rs")); }',
        ):
            with self.subTest(reference=reference):
                changed = dict(files)
                changed["src/lib.rs"] += "\n" + reference
                self.assertNotIn("src/reader.rs", self.classify(changed))

    def test_unknown_production_include_fails_closed(self):
        files = {"src/lib.rs": 'include!(env!("RUST_SOURCE_FIXTURE"));'}
        with self.assertRaisesRegex(ValueError, "unable to resolve Rust source edge"):
            self.classify(files)
