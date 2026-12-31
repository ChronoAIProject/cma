"""Exercise the proof source scan with the pinned Rust parser."""

import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from audit import check_body
from context import Checkout
from refusals import Refusal
from rust_surface import NIGHTLY


class ProofSourceTests(unittest.TestCase):
    def setUp(self):
        checkout = Checkout(Path(__file__).resolve().parents[1])
        self.enterContext(patch.dict(os.environ, checkout.environment()))
        self.root = Path(self.enterContext(TemporaryDirectory()))

    def write(self, path, source):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(source, encoding="utf-8")

    def scan(self, source, path="src/lib.rs", client="formal/client", code=None):
        self.write(path, source)
        if code is None:
            check_body(self.root / "src", self.root / client)
        else:
            with self.assertRaises(Refusal) as refused:
                check_body(self.root / "src", self.root / client)
            self.assertEqual(refused.exception.code, code)
            self.assertIn(path, str(refused.exception))

    def test_strings_and_comments_are_not_proof_escapes(self):
        self.scan('''/// A message can say external.
#[doc = "The label can say external_body."]
fn message(flag: bool) -> &'static str {
    /* assume /* admit */ axiom */
    let _ = (b"trusted", br#"ignore"#, c"external", cr#"admit"#);
    let _ = r#"#[path = "outside.rs"]"#;
    if flag { "invalid external context" } else { r##"assume external_body"## }
}
verus! { exec fn label() -> &'static str { "external" } }
''')

    def test_actual_escapes_are_refused_in_rust_and_verus(self):
        for source in (
            "use vstd::prelude::admit as shortcut;",
            "fn check() { let _ = Some({ r#assume(false); 1 }); }",
            "verus! { proof fn check() { assert(true) by { vstd::prelude::admit(); }; } }",
            "#[cfg_attr(verus_keep_ghost, verifier::external_body)]\nfn check() {}",
            "#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures assume(false),))]\nfn check() {}",
            "#[verifier::r#external_fn_specification]\nfn check() {}",
            "fn check() { assume_specification(); }",
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-UNCHECKED")

    def test_admit_on_a_receiver_can_be_declared_and_called(self):
        self.scan("""
struct Gate;
trait Check { fn admit(&self) -> bool; }
impl Check for Gate { fn admit(&self) -> bool { true } }
impl Gate { fn r#admit<T>(&self) -> bool { true } }
fn use_gate(gate: Gate) {
    let _ = gate.r#admit::<bool>();
    assert!(matches!(gate.r#admit::<bool>(), true));
    assert!((gate).r#admit::<bool>());
}
""")

    def test_free_admit_and_assume_are_refused_even_with_a_receiver_call(self):
        source = "fn check(gate: Gate) { gate.admit(); %s }"
        for call in (
            "admit();", "r#admit();", "admit!();", "mod_name::admit();",
            "vstd::prelude::r#admit();", "assert!(admit());", "assert!(0..admit());",
            "outer! { admit(); }", "let _ = admit;", "use vstd::prelude::admit as finish;",
            "assume(false);", "r#assume(false);", "assume!(false);", "gate.assume(false);",
        ):
            for path in (
                "src/lib.rs", "src/part/edge_tests.rs", "src/rules/check_spec.rs",
                "formal/client/nested/one.rs",
            ):
                with self.subTest(path=path, call=call):
                    self.scan(source % call, path=path, code="INV-UNCHECKED")
                    self.write(path, "" if path.endswith("_spec.rs")
                               else "fn check(gate: Gate) { gate.admit(); }")

    def test_admit_in_opaque_macro_tokens_and_free_definitions_is_refused(self):
        for source in (
            "fn admit() {}",
            "fn check(gate: Gate) { arbitrary!(gate.admit()); }",
            "fn check(gate: Gate) { assert!(arbitrary!(gate.admit())); }",
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-UNCHECKED")

    def test_ordinary_identifiers_can_start_with_assume(self):
        self.scan('''
use library::{assume_ready as check, r#assume_color};
fn ordinary() {
    check();
    assume_color();
    library::Shape::assume_new_value();
    library::assume_label!("assume");
    library::assume量();
    library::assume\u0301();
}
verus! { proof fn distinguish() { assume_specification_notes(); } }
''')

    def test_assumption_keywords_and_builtins_are_refused_in_all_token_contexts(self):
        for source in (
            "verus! { proof fn check() { assume(false); } }",
            "verus! { pub assume_specification [<Shape as Builder>::build]() ensures true; }",
            "proof! { ::verus_builtin::r#assume_(false); }",
            "use vstd::{prelude::{r#assume_ as vérifier}}; fn check() { vérifier(false); }",
            "pub use vstd::prelude::assume_ as shortcut;",
            "use vstd::prelude::*; fn check() { assume_(false); }",
            "vstd::prelude::r#assume /* gap */ ![false];",
            "outer! { nested! { r#assume_(false); } }",
            "fn check() { Ghost::<bool>::assume_new(); }",
            "fn check() { Tracked::<bool>::r#assume_new_fallback(|| false); }",
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-UNCHECKED")

    def test_assumption_and_external_attributes_are_refused_inside_macro_tokens(self):
        for name in (
            "assume_compatibility_with_trait_spec", "assume_external_impl",
            "assume_termination", "assume_unsupported_attributes",
            "external", "external_body", "external_fn_specification", "external_type_specification",
            "external_trait_specification", "external_trait_extension", "external_derive",
        ):
            with self.subTest(name=name):
                self.scan(f"verus! {{ #[cfg_attr(verus_keep_ghost, verifier::r#{name})] fn check() {{}} }}",
                          code="INV-UNCHECKED")

    def test_module_path_can_name_a_scanned_descendant(self):
        source = '#[path = "nested/part.rs"] mod part;'
        self.write("src/nested/part.rs", "fn ordinary() {}")
        self.scan(source)
        self.scan('#[path = "nested/missing.rs"] mod missing;', code="INV-CFG")
        self.write("src/lib.rs", source)
        self.write("src/nested/part.rs", "fn unchecked() { admit(); }")
        with self.assertRaises(Refusal) as refused:
            check_body(self.root / "src", self.root / "formal/client")
        self.assertEqual(refused.exception.code, "INV-UNCHECKED")
        self.assertIn("src/nested/part.rs", str(refused.exception))

    def test_checks_nested_sources_and_both_client_layouts(self):
        self.scan("fn check() { admit(); }", path="src/part/edge_tests.rs", code="INV-UNCHECKED")
        self.write("src/part/edge_tests.rs", "fn check() {}")
        for client in ("formal/client", "formal/client/nested/one.rs"):
            with self.subTest(client=client):
                self.scan("fn check() { admit(); }", path="formal/client/nested/one.rs",
                          client=client, code="INV-UNCHECKED")

    def test_ghost_trait_item_does_not_admit_executable_code(self):
        ghost = "closed spec fn view(&self) -> Seq<u8> { Seq::empty() }"
        self.scan(f"trait Sink {{ #[cfg(verus_keep_ghost)] ::vstd::prelude::verus_trait_impl! {{ {ghost} }} }}")
        for content in ("fn append(&mut self) {}", ghost + " fn append(&mut self) {}",
                        "closed spec fn view(&self) -> Seq<u8> { fn hidden() {} Seq::empty() }"):
            with self.subTest(content=content):
                self.scan(f"trait Sink {{ #[cfg(verus_keep_ghost)] ::vstd::prelude::verus_trait_impl! {{ {content} }} }}",
                          code="INV-CFG")

    def test_qualified_ghost_proof_statement_does_not_admit_rust_statements(self):
        self.scan("fn f() { #[cfg(verus_keep_ghost)] ::vstd::prelude::proof! { assert(true); } }")
        self.scan("fn f() { #[cfg(verus_keep_ghost)] ::vstd::prelude::proof_decl! { let ghost x = 0; } }")
        self.scan("fn f() { #[cfg(verus_keep_ghost)] proof! { hidden(); } }", code="INV-CFG")

    def test_path_attributes_cannot_redirect_the_module_scan(self):
        self.write("outside.rs", "#[verifier::external_body] fn check() {}")
        for source in (
            '#[path = "../outside.rs"] mod redirected;',
            '#[r#path /* comment */ = r"../outside.rs"] mod redirected;',
            'verus! { #[path = "../outside.rs"] mod redirected; }',
            '#[cfg_attr(not(test), path = "../outside.rs")] mod redirected;',
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-CFG")
        self.scan('#[path = "../external.rs"] mod redirected;', code="INV-UNCHECKED")
        self.scan('include!("../external.rs");', code="INV-UNCHECKED")
        self.scan('#[path = "../assume_notes.rs"] mod redirected;', code="INV-UNCHECKED")
        self.scan('include!("../assume_notes.rs");', code="INV-UNCHECKED")
        self.write("src/normal.rs", "fn check() {}")
        self.scan("mod normal;")

    def test_top_level_module_paths_require_a_scanned_sibling(self):
        self.write("src/sibling.rs", "fn check() {}")
        self.scan('#[path = "sibling.rs"] mod named;')
        self.write("formal/client/sibling.rs", "proof fn check() {}")
        self.scan('#[path = "sibling.rs"] mod named;', path="formal/client/client.rs")
        self.scan('#[path = "absent.rs"] mod missing;', code="INV-CFG")
        self.scan('mod inner { #[path = "sibling.rs"] mod nested; }', code="INV-CFG")
        self.write("outside.rs", "fn check() {}")
        (self.root / "src/alias.rs").symlink_to("../outside.rs")
        self.scan('#[path = "alias.rs"] mod linked;', code="INV-CFG")
        self.scan('mod sibling;', path="src/lib.rs")
        self.write("src/sibling.rs", "fn check() { admit(); }")
        with self.assertRaises(Refusal) as refused:
            check_body(self.root / "src", self.root / "formal/client")
        self.assertEqual(refused.exception.code, "INV-UNCHECKED")
        self.assertIn("sibling.rs", str(refused.exception))

    def test_source_path_tokens_are_distinct_from_named_message_arguments(self):
        self.scan('''
record!(path = "external");
#[cfg_attr(not(verus_keep_ghost), error("bad value {path}", path = "external"))]
struct Error;
fn message() -> String { format!("{path}", path = "external") }
''')
        for source in (
            'mod inline { #![cfg_attr(all(), path = "..")] mod redirected; }',
            'verus! { #![cfg_attr(all(), cfg_attr(all(), path = "../outside.rs"))] mod redirected; }',
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-CFG")

    def test_source_includes_require_a_literal_to_an_audited_file(self):
        self.write("outside.rs", "fn outside() {}")
        for source in (
            'include /* trivia */ !("../outside.rs");',
            'verus! { r#include /* trivia */ !("../outside.rs"); }',
            'use core::{include as load}; load!("../outside.rs");',
            '#[cfg(verus_keep_ghost)] include!("/outside_spec.rs");',
            '#[cfg(verus_keep_ghost)] include!("missing_spec.rs");',
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-CFG")
        self.scan(r'include!("../exte\x72nal.rs");', code="INV-UNCHECKED")
        self.scan("fn ordinary() {}")
        self.scan('include!("../outside.rs");', path="src/limits_spec.rs", code="INV-CFG")
        self.write("src/limits_spec.rs", "spec fn bound() -> int { 42 }")
        self.write("formal/client/helper.rs", "proof fn helper() {}")
        self.scan('include!("../helper.rs");', path="formal/client/nested/check.rs")

    def test_recovered_invalid_tokens_refuse_the_scan(self):
        for source in (
            "fn check() { let _ = §; }",
            'fn check() { let _ = "unterminated; admit(); }',
            r'fn check() { let _ = "\u{110000}"; }',
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-CFG")
        self.scan(r'fn check() { let _ = r"\u{110000}"; }')

    def test_existing_conditional_code_rules(self):
        self.write("src/limits_spec.rs", "spec fn limit() -> int { 32 }")
        self.scan('''#[cfg(verus_keep_ghost)]
include!("limits_spec.rs");
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures out == 32,))]
fn limit() -> u32 { 32 }
#[cfg_attr(not(verus_keep_ghost), error("bad value {path}", path = .0))]
struct Error(u32);
#[cfg(test)]
fn test_limit() {}
''')
        for source in (
            'include!("../elsewhere.rs");',
            '#[cfg(feature = "elsewhere")] fn check() {}',
            '# /* trivia */ [cfg(any())] fn check() {}',
            '#![cfg(any())]\nfn check() {}',
            'fn check() { r#cfg /* trivia */ !(any()); }',
            '#[verifier::bit_vector] fn check() {}',
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-CFG")
        self.scan("fn check() {}")
        self.write("formal/client/vector.rs", "#[verifier::bit_vector] proof fn check() {}")
        self.scan('include!("vector.rs");', path="formal/client/client.rs")
        self.scan("fn unapproved() {}", path="src/limits_spec.rs", code="INV-CFG")
        self.scan('# [cfg(any())] spec fn bound() -> int { 42 }', path="src/limits_spec.rs", code="INV-CFG")

    def test_unavailable_parser_results_cannot_pass_the_scan(self):
        command = ["rust-analyzer", "+" + NIGHTLY, "parse", "--json"]
        self.write("src/lib.rs", "fn check() {}")
        for result in (subprocess.TimeoutExpired(command, 30), subprocess.CalledProcessError(1, command)):
            with self.subTest(result=result), patch("vocabulary.subprocess.check_output", side_effect=result) as run:
                with self.assertRaises(type(result)):
                    check_body(self.root / "src", self.root / "formal/client")
                run.assert_called_once_with(command, input=b"fn check() {}", timeout=30)

    def test_ghost_specs_allow_prophetic_but_refuse_other_verifier_impl_and_path_escapes(self):
        self.write("src/other.rs", "pub fn exec_only() {}")
        self.scan(
            "verus! {\n"
            "#[verifier::prophetic]\n"
            "pub open spec fn ready() -> bool { true }\n"
            "impl vstd::std_specs::cmp::PartialEqSpecImpl for Foo {\n"
            "    open spec fn obeys_eq_spec() -> bool { true }\n"
            "}\n"
            'pub open spec fn msg() -> &\'static str { "fn impl #[cfg(x)]" }\n'
            "}\n",
            path="src/rule_spec.rs",
        )
        for source in (
            "verus! { #[verifier::bit_vector] pub open spec fn p() -> bool { true } }",
            "verus! { #![verifier::prophetic] pub open spec fn p() -> bool { true } }",
            "verus! { #[r#verifier::prophetic] pub open spec fn p() -> bool { true } }",
            "verus! { impl<T> Copy for Foo<T> {} }",
            "verus! { impl\nMyTrait for Foo {} }",
            "verus! { pub open r#spec fn p() -> bool { true } }",
            '#[path = "other.rs"] mod hidden;',
            "#[cfg(test)] spec fn p() -> bool { true }",
        ):
            with self.subTest(source=source):
                self.scan(source, path="src/rule_spec.rs", code="INV-CFG")
        self.scan("verus! { #[verifier::external_trait_specification] pub trait T {} }",
                  path="src/rule_spec.rs", code="INV-UNCHECKED")
        self.write("src/rule_spec.rs", "verus! { pub open spec fn p() -> bool { true } }")
        self.scan("#[verifier::prophetic]\npub fn f() {}", code="INV-CFG")

    def test_allowlisted_cfg_attr_cannot_piggyback_or_swallow_conditional_code(self):
        for source in (
            "#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == 1), cfg(any()))]\npub fn f() -> u32 { 0 }",
            "#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == 1), verifier::rlimit(0))]\npub fn f() -> u32 { 1 }",
            "#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == 1))] #[cfg(not(verus_keep_ghost))] #[cfg_attr(all(), allow(unused))]\npub fn f() -> u32 { 0 }",
            '#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == 1))] #[cfg(not(verus_keep_ghost))] pub fn f() -> &\'static str { "))]" }',
            "#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cfg!(all())))]\npub fn f() -> u32 { 1 }",
            "#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r#verus_keep_ghost))]\npub fn f() -> u32 { 1 }",
            "#[cfg_attr(not(verus_keep_ghost), serde(default), cfg(any()))]\npub struct S;",
            '#[cfg_attr(not(verus_keep_ghost), error("x"),\n    cfg(feature = "bypass"))]\npub struct E;',
            "#[cfg(verus_keep_ghost)]\npub fn sneaky() {}",
            "#[r#cfg(test)]\nfn sneaky() {}",
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-CFG")
        self.scan('pub fn msg() -> &\'static str { "#[cfg(unix)] cfg!(unix) include!(\\"a.rs\\") verus_keep_ghost #[verifier::bit_vector]" }')

    def test_macro_imports_symlinked_dirs_include_normalization_and_malformed_tokens(self):
        for source in (
            'use core::cfg as check; pub fn f() -> bool { check!(feature = "bypass") }',
            "verus! { use core::cfg as check; pub fn f() -> bool { check!(all()) } }",
            "use core::cfg::{self as check}; pub fn f() -> bool { check!(all()) }",
            'use core::include::{self as load}; load!("../outside.rs");',
            "pub fn f() { /* unterminated admit(); }",
            "pub fn f() { /* outer /* inner */ admit(); }",
            r"pub fn f() -> char { '\u{110000}' }",
            r"pub fn f() { let _ = '\'; admit(); }",
            "pub fn f() { let _ = b'a; admit(); }",
            'pub fn f() { let _ = "hello"admit; }',
        ):
            with self.subTest(source=source):
                self.scan(source, code="INV-CFG")
        self.scan(
            "mod include { pub fn x() {} }\n"
            "mod cfg { pub fn y() {} }\n"
            "use crate::include::x;\n"
            "use crate::cfg::y;\n"
            "pub fn f<'a>(include: &'a str) -> impl Sized + use<'a> { include }\n"
            r"pub fn ok() -> (char, u8) { /* a /* b */ c */ ('\'', b'\xff') }" "\n"
        )
        self.write("formal/client/other.rs", "proof fn helper() {}")
        for bad_path in ("missing/../other.rs", "other.rs/../other.rs", "other.rs/", "other.rs/."):
            with self.subTest(bad_path=bad_path):
                self.scan(f'include!("{bad_path}");', path="formal/client/client.rs", code="INV-CFG")
        self.write("formal/client/client.rs", 'include!("other.rs");')
        self.write("outside/mod.rs", "#[verifier::external_body]\npub fn hidden() {}")
        (self.root / "src/linked").symlink_to("../outside")
        with self.assertRaises(Refusal) as refused:
            check_body(self.root / "src", self.root / "formal/client")
        self.assertEqual(refused.exception.code, "INV-CFG")
        self.assertIn("src/linked", str(refused.exception))
