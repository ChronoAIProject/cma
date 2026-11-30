from pathlib import Path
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


if __name__ == "__main__":
    unittest.main()
