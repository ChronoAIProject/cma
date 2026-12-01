from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import effective_config_reads as gate

SOURCE_ROOT = Path(__file__).resolve().parents[2]
PROBE = "api/crates/cma/src/producer_token.rs"


class GateTests(unittest.TestCase):
    def test_unregistered_reads_are_rejected_in_a_copy_of_real_source(self):
        source = (SOURCE_ROOT / PROBE).read_bytes()
        original = gate.read_sites(PROBE, source)
        cases = (
            b'fn injected() { let _ = std::env::var("UNPREFIXED"); }',
            b'use std::env::var as injected_read;',
            b'use std::env as injected_env;',
            b'use std::env::{self, Args};',
            b'fn injected(name: &str) { let _ = std::env::var(name); }',
            b'#[cfg(feature = "optional")] fn injected() { let _ = std::env::var_os("SYNTHETIC"); }',
            b'macro_rules! injected { () => { std::env::var("SYNTHETIC") }; }',
            b'fn injected() { let _ = std::env::vars_os(); }',
            b'fn injected() { let read = std::env::var; let _ = read("SYNTHETIC"); }',
            b'const INJECTED: Option<&str> = option_env!("SYNTHETIC");',
            b'fn injected() { let _ = dotenvy::dotenv(); }',
            b'unsafe extern "C" { fn getenv(input: *const i8) -> *mut i8; }\n'
            b'fn injected() { unsafe { getenv(std::ptr::null()); } }',
        )
        for added in cases:
            with self.subTest(added=added), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                file = root / PROBE
                file.parent.mkdir(parents=True)
                file.write_bytes(source + b"\n" + added + b"\n")
                old = {PROBE: [[*key, count] for key, count in sorted(original.items())]}
                delta = list(gate.changes(old, gate.inventory(root)))
                self.assertTrue(any("unclassified" in item for item in delta), delta)

    def test_registered_lookup_replaces_the_raw_read(self):
        path = "api/crates/cma/src/fixture.rs"
        raw = b'fn read() { let _ = std::env::var("SYNTHETIC"); }'
        old = gate.read_sites(path, raw)
        new = gate.read_sites(path, b'fn read() { let _ = lookup.read(&SETTING, recorder); }')
        self.assertTrue(old)
        self.assertFalse(new)

    def test_only_registered_adapter_can_discover_environment_keys(self):
        adapter = b"""impl ProcessEnv {
            fn names_with_prefix(prefix: &str) { prefixed_names(std::env::vars_os(), prefix); }
        }"""
        self.assertFalse(gate.read_sites(gate.ADAPTER, adapter))
        self.assertTrue(gate.read_sites(PROBE, adapter))
        self.assertTrue(gate.read_sites(gate.ADAPTER, adapter.replace(b"ProcessEnv", b"Other")))
        self.assertTrue(gate.read_sites(
            gate.ADAPTER, adapter.replace(b"names_with_prefix", b"unregistered"),
        ))
        self.assertTrue(gate.read_sites(gate.ADAPTER, adapter.replace(
            b"std::env::vars_os()", b"{ let read = std::env::vars_os; read() }",
        )))
        self.assertTrue(gate.read_sites(gate.ADAPTER, adapter.replace(b"prefixed_names", b"collect")))

    def test_test_attributes_do_not_bless_neighboring_runtime_reads(self):
        cases = gate.read_sites(PROBE, b"""
        #[cfg(test)]
        mod checks {
            #[test]
            fn read() { drop(std::env::var("TEST_INPUT")); }
        }
        fn production() { drop(std::env::var("RUNTIME_INPUT")); }
        fn command() { std::process::Command::new("fixture").env("INSERT", "value"); }
        """)
        self.assertEqual(sorted(key[0] for key in cases), ["runtime", "test"])

    def test_invalid_syntax_fails_closed(self):
        with self.assertRaises(ValueError):
            gate.read_sites(PROBE, b"fn invalid() {")

    def test_inventory_batches_round_trip_and_detect_obsolete_classification(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / gate.BASELINE.parent).mkdir(parents=True)
            original = {PROBE: [["runtime", "env_read", "1" * 64, 1]]}
            gate.write_inventory(root, original)
            self.assertEqual(gate.read_inventory(root), original)
            self.assertFalse(list(gate.changes(original, {})))
            self.assertIn("obsolete", next(gate.changes(original, {}, include_obsolete=True)))


    def inventory(self, files, crate_name="cma"):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            crate = root / "api/crates" / crate_name
            for name, body in files.items():
                path = crate / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(body)
            return {
                Path(name).relative_to(Path("api/crates") / crate_name).as_posix(): rows
                for name, rows in gate.inventory(root).items()
            }

    def test_external_test_modules_and_includes_inherit_rust_cfg(self):
        entries = self.inventory({
            "src/main.rs": "#[cfg(all(test, unix))] mod fixture;",
            "src/fixture.rs": 'mod data; mod nested { include!("included.rs"); }',
            "src/fixture/data.rs": 'fn read() { std::env::var("FIXTURE").ok(); }',
            "src/included.rs": 'fn read() { std::env::var_os("FIXTURE").is_some(); }',
        })
        self.assertEqual(set(entries), {"src/fixture/data.rs", "src/included.rs"})
        for rows in entries.values():
            self.assertEqual(rows[0][:2], ["test", "env_read"])

    def test_source_reachable_from_a_custom_binary_remains_runtime(self):
        entries = self.inventory({
            "Cargo.toml": '[[bin]]\nname = "tool"\npath = "tool.rs"\n',
            "src/lib.rs": '#[cfg(test)] #[path = "../tool.rs"] mod tool;',
            "tool.rs": 'fn read() { std::env::var("RUNTIME").ok(); }',
        })
        self.assertEqual(entries["tool.rs"][0][:2], ["runtime", "env_read"])

    def test_reviewed_eg_fixture_binary_requires_a_test_only_source_graph(self):
        manifest = (SOURCE_ROOT / "api/crates/cmaeg/Cargo.toml").read_text()
        for fixture, source, kind in (
            ("tests/support/media_probe.rs",
             'fn main() { println!("{}", std::env::vars_os().count()); }', "macro_read"),
            ("tests/admission_fixture/fixture.rs",
             'fn main() { std::env::var_os("EG_DIAGNOSTIC_CONFIG"); }', "env_read"),
        ):
            with self.subTest(fixture=fixture):
                files = {"Cargo.toml": manifest, fixture: source}
                baseline = self.inventory(files, "cmaeg")
                self.assertEqual(baseline[fixture][0][:2], ["test", kind])
                files["src/main.rs"] = f'#[path = "../{fixture}"] mod probe;'
                runtime = self.inventory(files, "cmaeg")
                self.assertEqual(runtime[fixture][0][:2], ["runtime", kind])
                self.assertTrue(any("unclassified runtime" in row
                                    for row in gate.changes(baseline, runtime)))

    def test_a_cfg_that_also_runs_in_production_keeps_runtime_reads(self):
        entries = self.inventory({
            "src/lib.rs": '#[cfg(any(test, feature = "feature"))] mod checks;',
            "src/checks.rs": 'fn read() { std::env::var("RUNTIME").ok(); }',
        })
        self.assertEqual(entries["src/checks.rs"][0][:2], ["runtime", "env_read"])

    def test_local_config_imports_are_not_loaders(self):
        source = b"""
        mod config {}
        use crate::{domain::Thing, config::{self as settings, Config}};
        use super::config::Config as ParentConfig;
        use self::config::Config as OwnConfig;
        use config::Config as SiblingConfig;
        """
        self.assertFalse(gate.read_sites(PROBE, source))

    def test_external_config_loaders_and_ffi_imports_are_detected(self):
        source = b"""
        use config::{Config as External, File};
        use ::config::Config as Absolute;
        use libc::{getenv as env_read, secure_getenv as secure_read};
        """
        self.assertEqual(sum(gate.read_sites(PROBE, source).values()), 3)
        shadowed = b"mod config {} use ::config::Config as Absolute;"
        self.assertEqual(sum(gate.read_sites(PROBE, shadowed).values()), 1)

    def test_legacy_reclassification_preserves_runtime_check_and_counts(self):
        digest = "1" * 64
        path = PROBE
        old = {path: [["runtime", "env_read", digest, 1]]}
        demoted = {path: [["test", "env_read", digest, 1]]}
        self.assertFalse(list(gate.changes(old, demoted)))
        self.assertTrue(list(gate.changes(demoted, old)))
        duplicated = {path: [["runtime", "env_read", digest, 1], *demoted[path]]}
        self.assertTrue(list(gate.changes(old, duplicated)))

    def test_build_macros_in_other_macros_are_not_runtime_reads(self):
        source = b'const NAME: &str = concat!("service-", env!("CARGO_PKG_NAME"));'
        self.assertEqual({key[:2] for key in gate.read_sites(PROBE, source)}, {("build", "build_env")})


    def gate(self, root, *args):
        return subprocess.run(
            [sys.executable, "-B", gate.__file__, "--root", str(root), *args],
            capture_output=True, text=True,
        )

    def test_real_producer_token_route_rejects_alias_chain(self):
        source = (SOURCE_ROOT / PROBE).read_text()
        signature = "async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {"
        self.assertEqual(source.count(signature), 1)
        imports = "use std as probe_platform;\nuse probe_platform::env as probe_inputs;\n"
        start = source.index("\nuse ") + 1
        mutated = (
            source[:start] + imports + source[start:]
        ).replace(signature, signature + '\n        let _ = probe_inputs::var("UNREGISTERED_PROBE");')
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            file = root / PROBE
            file.parent.mkdir(parents=True)
            file.write_text(source)
            (root / gate.BASELINE.parent).mkdir(parents=True)
            gate.write_inventory(root, gate.inventory(root))
            self.assertEqual(self.gate(root).returncode, 0)
            file.write_text(mutated)
            result = self.gate(root)
            self.assertEqual(result.returncode, 1, result.stderr + result.stdout)
            self.assertIn(f"{PROBE}: unclassified runtime", result.stderr)

    def test_external_environment_loader_and_grouped_reexports_are_detected(self):
        for source in (
            b'use config::Source; fn read() { config::Environment::with_prefix("FIXTURE").collect(); }',
            b'fn read() { config::Environment::with_prefix("FIXTURE").collect(); }',
            b'pub use std::{self as platform, sync}; pub use platform::{env as inputs};',
            b'extern crate std as platform; use platform::env as inputs; fn read() { inputs::var("FIXTURE").ok(); }',
        ):
            with self.subTest(source=source):
                self.assertTrue(gate.read_sites(PROBE, source))

    def test_macro_read_called_by_the_production_token_provider_is_rejected(self):
        source = (SOURCE_ROOT / PROBE).read_text()
        signature = "async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {"
        self.assertEqual(source.count(signature), 1)
        macro = """
        macro_rules! probe_input {
            () => {{
                use std as platform;
                use platform::env as inputs;
                inputs::var("SYNTHETIC")
            }};
        }
        """
        start = source.index("\nuse ") + 1
        mutated = (source[:start] + macro + source[start:]).replace(
            signature, signature + "\n        let _ = probe_input!();",
        )
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            file = root / PROBE
            file.parent.mkdir(parents=True)
            file.write_text(source)
            (root / gate.BASELINE.parent).mkdir(parents=True)
            gate.write_inventory(root, gate.inventory(root))
            self.assertEqual(self.gate(root).returncode, 0)
            file.write_text(mutated)
            for args in ((), ("--strict", "am")):
                with self.subTest(args=args):
                    result = self.gate(root, *args)
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertIn(f"{PROBE}: unclassified runtime macro_read", result.stderr)

    def test_macro_configuration_loader_is_classified(self):
        for body in (
            'use config::{Environment as Input, Source}; Input::with_prefix("SYNTHETIC").collect();',
            'use config::Source; config::Environment::with_prefix("SYNTHETIC").collect();',
            'use std::{env as inputs, sync}; inputs::vars();',
            'extern crate std as platform; platform::env::vars();',
        ):
            with self.subTest(body=body):
                source = f"macro_rules! check {{ () => {{{body}}}; }}"
                self.assertEqual(
                    {key[:2] for key in gate.read_sites(PROBE, source)}, {("runtime", "macro_read")},
                )

    def test_business_macro_tokens_are_accepted(self):
        source = """
        macro_rules! report {
            ($value:expr) => {{
                use std::sync::Arc;
                use crate::config::Config;
                // A literal or comment containing a path is not a read.
                let _ = "config::Environment";
                Arc::new(Config::from($value))
            }};
        }
        """
        self.assertFalse(gate.read_sites(PROBE, source))

    def assert_runtime_reference_reopens_test_inventory(self, reference, diagnostic):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "api/crates/cma/src"
            source.mkdir(parents=True)
            lib = source / "lib.rs"
            baseline = '#[cfg(test)] #[path = "reader.rs"] mod tests;\n'
            lib.write_text(baseline)
            (source / "reader.rs").write_text('fn read() { std::env::var("FIXTURE").ok(); }')
            (root / gate.BASELINE.parent).mkdir(parents=True)
            gate.write_inventory(root, gate.inventory(root))
            for args in ((), ("--strict", "am")):
                self.assertEqual(self.gate(root, *args).returncode, 0)
            lib.write_text(baseline + reference)
            for args in ((), ("--strict", "am")):
                result = self.gate(root, *args)
                self.assertEqual(result.returncode, 1, (reference, args, result.stdout, result.stderr))
                self.assertIn(diagnostic, result.stderr)

    def test_conditional_module_path_reopens_test_inventory(self):
        self.assert_runtime_reference_reopens_test_inventory(
            '#[cfg_attr(not(test), path = "reader.rs")] mod runtime;',
            "reader.rs: unclassified runtime env_read",
        )

    def test_concat_include_reopens_test_inventory(self):
        self.assert_runtime_reference_reopens_test_inventory(
            '#[cfg(not(test))] mod runtime { include!(concat!("reader", ".rs")); }',
            "reader.rs: unclassified runtime env_read",
        )

    def test_unknown_production_include_fails_closed(self):
        self.assert_runtime_reference_reopens_test_inventory(
            'include!(env!("RUST_SOURCE_FIXTURE"));',
            "unable to resolve Rust source edge",
        )


if __name__ == "__main__":
    unittest.main()
