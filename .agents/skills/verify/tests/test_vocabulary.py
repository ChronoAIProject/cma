"""Use parsed Rust syntax, including disabled code and expression macros."""

import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from context import Checkout

from vocabulary import source


class VocabularyTests(unittest.TestCase):
    def findings(self, text, files=None):
        checkout = Checkout(Path(__file__).resolve().parents[1])
        with TemporaryDirectory() as tmp, patch.dict(os.environ, checkout.environment()):
            root = Path(tmp) / "crate"
            root.mkdir()
            (root / "lib.rs").write_text(text, encoding="utf-8")
            for name, data in (files or {}).items():
                (root / name).write_bytes(data)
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

    def test_continuation_uses_rusts_whitespace_set(self):
        for space in (" \t", "\r\n\t"):
            with self.subTest(space=space):
                self.assertEqual(self.findings(f'const VALUE: &str = "e\\\n{space}g";'), [
                    "F3 common/lib.rs:1: forbidden service literal (eg)",
                ])
        for space in ("\u00a0", "\u2028", "\u000c", "\u000b"):
            with self.subTest(space=space):
                self.assertEqual(self.findings(f'const VALUE: &str = "e\\\r\n {space}g";'), [])

    def test_invalid_literals_report_their_line_and_scan_the_next_token(self):
        for literal in (r'"\u{110000}"', r'"\u{D800}"', r'"\u{_}"', r'"\u{0000065}"',
                        r'"\u{_65}"', r'"\qhidden"', r'"\x6"', r'"\xFF"', r'b"\u{65}"',
                        'br"é"', r'c"\x00"', r'c"\u{0}"', '"text"suffix'):
            with self.subTest(literal=literal):
                errors = self.findings(f'const BAD: () = {literal};\nconst VALUE: &str = "eg_queue";')
                self.assertEqual(len(errors), 2)
                self.assertTrue(errors[0].startswith("F3 common/lib.rs:1: invalid Rust literal"))
                self.assertNotIn(literal, errors[0])
                self.assertEqual(errors[1], "F3 common/lib.rs:2: forbidden service literal (eg)")

    def test_nested_and_mixed_concat_arguments_are_scanned(self):
        for value, word in [
            ('::std::concat![r"ga", /* trivia */ "teway",]', "gateway"),
            ('''concat!{'g', '\\x61', '\\u{74}', "e", ::core::concat!["way"],}''', "gateway"),
            ('''format!("{}", concat!('e', 'g'))''', "eg"),
            ('''concat!(true, "/", concat!('a', 'm'))''', "am"),
            ('''r#concat!("ga", "teway")''', "gateway"),
        ]:
            with self.subTest(value=value):
                errors = self.findings(f"#[cfg(any())]\nfn read() {{ let _ = {value}; }}")
                self.assertIn(f"F3 common/lib.rs:2: forbidden service literal ({word}) "
                              "in possible concat! value", errors)

    def test_concat_retains_literals_even_when_the_joined_value_is_neutral(self):
        self.assertEqual(self.findings('const VALUE: &str = concat!("eg", "ress");'), [
            "F3 common/lib.rs:1: forbidden service literal (eg)",
        ])

    def test_concat_checks_source_without_claiming_to_resolve_a_shadowed_macro(self):
        self.assertEqual(self.findings(
            'macro_rules! concat { ($($tokens:tt)*) => { "neutral" } }\n'
            'const VALUE: &str = concat!("ga", "teway");'), [
            "F3 common/lib.rs:1: unresolved string macro binding (requires compiler resolution)",
            "F3 common/lib.rs:2: forbidden service literal (gateway) in possible concat! value",
        ])

    def test_unsupported_concat_cannot_hide_a_direct_literal(self):
        for args in ('"gateway", 123u8', '"gateway" "value"', 'nested!(), "gateway"',
                     '"gateway",,', '"gateway"suffix'):
            with self.subTest(args=args):
                errors = self.findings(f'const VALUE: &str = concat!({args});')
                self.assertTrue(errors[0].startswith("F3 common/lib.rs:1: unresolved concat! value"))
                self.assertEqual(errors[1:], ["F3 common/lib.rs:1: forbidden service literal (gateway)"])

    def test_included_text_and_bytes_are_checked_at_the_call_site(self):
        self.assertEqual(self.findings(
            'const TEXT: &str = include_str!("label.txt");\n'
            'const BYTES: &[u8] = include_bytes!(r"encoded.txt");',
            {"label.txt": b"gateway", "encoded.txt": b"\xffam\x00"}), [
            "F3 common/lib.rs:1: forbidden service literal (gateway) in possible include_str! value",
            "F3 common/lib.rs:2: forbidden service literal (am) in possible include_bytes! value",
        ])

    def test_unavailable_include_and_computed_string_report_unresolved(self):
        errors = self.findings(
            'const VALUE: &str = include_str!("../label.txt");\n'
            'fn read() -> String { ["ga", "teway"].join("") }',
            {"../label.txt": b"gateway"})
        self.assertEqual(errors, [
            "F3 common/lib.rs:1: unresolved include_str! value (included file is unavailable within the crate)",
            "F3 common/lib.rs:2: unresolved string construction (literal array method call)",
        ])

    def test_neutral_supported_source_values(self):
        self.assertEqual(self.findings(
            'const TEXT: &str = concat!(r"unit", "ed", \'!\');\n'
            'const DATA: &str = include_str!("label.txt");',
            {"label.txt": b"neutral"}), [])

    def test_cfg_on_item_macro_and_macros_needing_expansion_are_checked(self):
        self.assertEqual(self.findings(
            '#[cfg(any())]\nconcat!("ga", "teway");\n'
            'const VALUE: &str = stringify!(ga teway);\n'
            'const ENV: &str = env!("UNIT_LABEL");'), [
            "F3 common/lib.rs:2: forbidden service literal (gateway) in possible concat! value",
            "F3 common/lib.rs:3: unresolved stringify! value (requires compiler expansion)",
            "F3 common/lib.rs:4: unresolved env! value (requires compiler expansion)",
        ])

    def test_plain_format_placeholders_cannot_hide_literal_fragments(self):
        self.assertEqual(self.findings(
            'fn read() -> String { format!("{{{}}}{}", "ga", "teway") }\n'
            'fn plain() -> String { format!("{}{}", "g", "eg") }\n'
            'fn nested() -> String { format!("{}{}", "ga", concat!("te", "way")) }\n'
            'fn other() -> String { format!("{1}{0}", "teway", "ga") }'), [
            "F3 common/lib.rs:1: forbidden service literal (gateway) in possible format! value",
            "F3 common/lib.rs:2: forbidden service literal (eg)",
            "F3 common/lib.rs:3: forbidden service literal (gateway) in possible format! value",
            "F3 common/lib.rs:4: unresolved format! value (unsupported format placeholders)",
        ])

    def test_unterminated_and_raw_literals_report_at_the_token(self):
        for literal in ('"end\\', 'r##"end"#', '"end\rnext"'):
            with self.subTest(literal=literal):
                error, = self.findings(f"const VALUE: &str = {literal}")
                self.assertTrue(error.startswith("F3 common/lib.rs:1: invalid Rust literal"))

    def test_non_ascii_bytes_do_not_hide_a_short_word(self):
        self.assertEqual(self.findings(
            r'const BYTES: &[u8] = b"eg\xc4\xb0";' "\n"
            r'const TEXT: &std::ffi::CStr = c"am\xc4\xb0";'), [
            "F3 common/lib.rs:1: forbidden service literal (eg)",
            "F3 common/lib.rs:2: forbidden service literal (am)",
        ])

    def test_renamed_and_locally_defined_value_macros_require_resolution(self):
        self.assertEqual(self.findings(
            'use std::concat as make;\n'
            'use sample::{value as format};\n'
            'macro_rules! include_str { ($x:tt) => { "neutral" } }\n'
            'use sample::concat;\n'
            'use sample::format::Value as Other;\n'
            'const VALUE: &str = make!("ga", "teway");'), [
            "F3 common/lib.rs:1: unresolved string macro binding (requires compiler resolution)",
            "F3 common/lib.rs:2: unresolved string macro binding (requires compiler resolution)",
            "F3 common/lib.rs:3: unresolved string macro binding (requires compiler resolution)",
            "F3 common/lib.rs:4: unresolved string macro binding (requires compiler resolution)",
        ])

    def test_unsupported_format_fragments_require_review(self):
        for call in (
            'format!("{a}{b}", a = "ga", b = "teway")',
            'format_args!("{a}{b}", a = concat!("g", "a"), b = "teway")',
            'format!("{}{}", ("ga"), ("teway"))',
            'format!("{}{}", include_str!("head.txt"), include_str!("tail.txt"))',
        ):
            with self.subTest(call=call):
                errors = self.findings(f"fn read() {{ let _ = {call}; }}",
                                       {"head.txt": b"ga", "tail.txt": b"teway"})
                self.assertEqual(len(errors), 1)
                self.assertTrue(errors[0].startswith(
                    f"F3 common/lib.rs:1: unresolved {call.split('!')[0]}! value"))
        self.assertEqual(self.findings(
            'fn read(a: &str, b: &str) { let _ = format!("{a}{b}"); }'), [])

    def test_include_rejects_paths_that_only_exist_after_normalization(self):
        for path in ("missing/../label.txt", "label.txt/../label.txt", "label.txt/", "label.txt/."):
            with self.subTest(path=path):
                errors = self.findings(f'const DATA: &[u8] = include_bytes!("{path}");',
                                       {"label.txt": b"neutral"})
                self.assertEqual(len(errors), 1)
                self.assertTrue(errors[0].startswith(
                    "F3 common/lib.rs:1: unresolved include_bytes! value"))

    def test_literal_array_construction_inside_macro_tokens(self):
        for expr in (
            'opaque!(["ga", "teway"].concat())',
            'opaque!(["ga", "teway"].join(""))',
            'opaque!(["ga", "teway"].r#join(""))',
            'opaque!(["ga", "teway"].join::<&str>(""))',
            '["ga", "teway"].r#join("")',
        ):
            with self.subTest(expr=expr):
                self.assertEqual(self.findings(f"fn read() {{ let _ = {expr}; }}"), [
                    "F3 common/lib.rs:1: unresolved string construction (literal array method call)",
                ])
        self.assertEqual(self.findings(
            'fn read() { let _ = opaque!(values["label"].join("")); }'), [])

    def test_wrapped_format_fragments_and_macro_rebindings_require_resolution(self):
        for call in (
            'format!("{}{}", &"ga", &"teway")',
            'format!("{}{}", {"ga"}, {"teway"})',
            'format!("{a}{b}", a = &"ga", b = &"teway")',
            'format!("e{}", &\'g\')',
            'format!("{}{}", "ga" as &str, "teway" as &str)',
        ):
            with self.subTest(call=call):
                errors = self.findings(f"fn read() {{ let _ = {call}; }}")
                self.assertEqual(len(errors), 1)
                self.assertTrue(errors[0].startswith("F3 common/lib.rs:1: unresolved format! value"))
        self.assertEqual(self.findings('fn read(x: &str) { let _ = format!("prefix: {}", &x); }'), [])
        for source_text in (
            'use std::concat::{self as build}; const V: &str = build!("ga", "teway");',
            'wrap! { use std::concat as make; const V: &str = make!("ga", "teway"); }',
            'wrap! { use std::concat::{self as make}; }',
            'wrap! { macro_rules! concat { ($($t:tt)*) => { "neutral" } } }',
        ):
            with self.subTest(source=source_text):
                self.assertEqual(self.findings(source_text), [
                    "F3 common/lib.rs:1: unresolved string macro binding (requires compiler resolution)",
                ])
        self.assertEqual(self.findings(
            "wrap! { use sample::format::Value as Other; "
            "fn f<'a>(concat: &'a str) -> impl Sized + use<'a> { concat } }"), [])

    def test_unterminated_tokens_and_symlinked_directories_report_f3_findings(self):
        self.assertEqual(
            self.findings('/* unterminated\nconst S: &str = "gateway";'),
            ["F3 common/lib.rs:1: invalid Rust comment (unterminated block comment)"],
        )
        for bad in (r"const C: char = '\'; const S: &str = " + '"gateway";',
                    'const B: u8 = b\'a; const S: &str = "gateway";'):
            with self.subTest(bad=bad):
                errors = self.findings(bad)
                self.assertEqual(len(errors), 1)
                self.assertTrue(errors[0].startswith("F3 common/lib.rs:1: invalid Rust literal"))
        checkout = Checkout(Path(__file__).resolve().parents[1])
        with TemporaryDirectory() as tmp, patch.dict(os.environ, checkout.environment()):
            outside = Path(tmp) / "outside"
            outside.mkdir()
            (outside / "mod.rs").write_text('const S: &str = "gateway";', encoding="utf-8")
            root = Path(tmp) / "crate"
            (root / "src").mkdir(parents=True)
            (root / "src/lib.rs").write_text("mod linked;", encoding="utf-8")
            (root / "src/linked").symlink_to(outside)
            package = {"manifest_path": str(root / "Cargo.toml"),
                       "metadata": {"cma": {"forbidden": ["gateway", "eg", "am"]}}}
            self.assertEqual(list(source("common", package)), [
                "F3 common/src/linked:1: unresolved symlinked source directory",
            ])

    def test_dereferenced_format_literals_require_resolution(self):
        for call in ('format!("{}{}", *&"ga", *&"teway")',
                     'format_args!("{}{}", *&"ga", *&"teway")'):
            with self.subTest(call=call):
                errors = self.findings(f"fn read() {{ let _ = {call}; }}")
                self.assertEqual(len(errors), 1)
                self.assertIn(f"unresolved {call.split('!')[0]}! value", errors[0])
        self.assertEqual(self.findings(
            'fn read(value: &&str) { let _ = format!("{}", *value); }'), [])

    def test_array_receivers_with_parentheses_or_function_pointer_types(self):
        for call in (
            '(["ga", "teway"]).join("")',
            '((["ga", "teway"])).join::<&str>("")',
            'opaque!(((["ga", "teway"])).join::<&str>(""))',
            'opaque!(match true { _ => (["ga", "teway"]).concat() })',
            'opaque!([vec![(|| "ga") as fn() -> &\'static str], '
            'vec![(|| "teway") as fn() -> &\'static str]].concat::<fn() -> &\'static str>())',
        ):
            with self.subTest(call=call):
                self.assertEqual(self.findings(f"fn read() {{ let _ = {call}; }}"), [
                    "F3 common/lib.rs:1: unresolved string construction (literal array method call)",
                ])
        for call in (
            'opaque!((values[0]).join(""))',
            'opaque!(make(["ga", "teway"]).join(""))',
            'opaque!(make::<&str>(["ga", "teway"]).join(""))',
            'opaque!(make!(["ga", "teway"]).join(""))',
            'opaque!(make!["ga", "teway"].join(""))',
            'opaque!((["ga", "teway"],).join(""))',
        ):
            with self.subTest(call=call):
                self.assertEqual(self.findings(f"fn read() {{ let _ = {call}; }}"), [])

    def test_unterminated_block_doc_comments_report_f3_findings(self):
        for opening in ("/**", "/*!"):
            with self.subTest(opening=opening):
                self.assertEqual(self.findings(
                    f'{opening} outer /* nested */ const LABEL: &str = "gateway";'), [
                    "F3 common/lib.rs:1: invalid Rust comment (unterminated block comment)",
                ])
                self.assertEqual(self.findings(f"{opening} outer /* nested */ done */\n"
                                              "fn read() {}"), [])

        self.assertEqual(self.findings('#[doc(/*! unclosed\nconst LABEL: &str = "gateway";'), [
            "F3 common/lib.rs:1: invalid Rust comment (unterminated block comment)",
        ])

    def test_literal_array_under_not_inside_macro_tokens(self):
        for receiver in ('["gate", "way"]', '(["gate", "way"])'):
            with self.subTest(receiver=receiver):
                self.assertEqual(self.findings(
                    f'fn read() {{ assert!(!{receiver}.concat().is_empty()); }}'), [
                    "F3 common/lib.rs:1: unresolved string construction (literal array method call)",
                ])
        self.assertEqual(self.findings(
            'fn read() { assert!(support::make!["gate", "way"].concat().is_empty()); }'), [])
