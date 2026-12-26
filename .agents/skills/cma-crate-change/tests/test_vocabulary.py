"""Use parsed Rust syntax, including disabled code and expression macros."""

import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from context import Checkout

from vocabulary import source


class VocabularyTests(unittest.TestCase):
    def findings(self, text):
        checkout = Checkout(Path(__file__).resolve().parents[1])
        with TemporaryDirectory() as tmp, patch.dict(os.environ, checkout.environment()):
            root = Path(tmp)
            (root / "lib.rs").write_text(text, encoding="utf-8")
            package = {"manifest_path": str(root / "Cargo.toml"),
                       "metadata": {"cma": {"forbidden": ["gateway", "eg", "am"]}}}
            return list(source("common", package))

    def test_source_values_are_checked_without_printing_their_contents(self):
        for literal in ('"eg_queue"', 'b"gateway_queue"', 'r##"eg-queue"##',
                        'br#"gateway_queue"#', 'c"am.queue"', r'"\x65g_queue"',
                        r'"gate\u{77}ay_queue"', 'concat!("gate", "way_queue")'):
            with self.subTest(literal=literal):
                errors = self.findings(f'#[cfg(any())]\nfn name() {{ let _ = {literal}; }}')
                self.assertTrue(any("common/lib.rs:2: forbidden service literal" in error for error in errors))
                self.assertNotIn("queue", str(errors))

    def test_docs_comments_and_substrings_are_not_policy(self):
        self.assertEqual(self.findings(
            '/// gateway\n#[doc = "gateway"]\nfn read() { /* eg */ let _ = "sample_egress"; }'), [])

    def test_cfg_names_and_real_identifiers_still_fail(self):
        errors = self.findings('#[cfg(feature = "eg")]\nfn GatewaySession() {}')
        self.assertTrue(any("lib.rs:1:" in error for error in errors))
        self.assertTrue(any("lib.rs:2:" in error and "GatewaySession" in error for error in errors))
