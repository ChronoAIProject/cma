"""Use pinned rustc and rustdoc to check block-local function ownership."""

import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

from cargo_inputs import Target
from generate import generate
from inventory import Function, compile_inventory, method_target
from proof_pipeline import marked
from ratchet import compare
from refusals import Refusal
from tool_pins import RUST


SOURCE = """#![allow(dead_code, non_local_definitions)]
trait Driver { fn run() -> u32; }
struct Reader;
/* EARLIER_IMPL */
impl Driver for Reader {
    fn run() -> u32 {
        struct Visitor<T>(T);
        trait Read<T> {
            fn required(&self) -> u32;
            fn default_value(&self) -> u32 { helper() }
        }
        fn helper() -> u32 { 1 }
        impl Visitor<u8> { fn value(&self) -> u8 { self.0 } }
        /* VISITOR_IMPLS */
        <Visitor<u8> as Read<u8>>::required(&Visitor(1))
    }
}
fn outer() -> u32 {
    trait Local { fn required(); fn default_value() -> u32 { 4 } }
    extern "C" { fn external(); }
    let f = || { fn helper() -> u32 { 5 } helper() };
    { fn helper() -> u32 { 6 } helper() + f() }
}
const NAMED: u32 = { fn helper() -> u32 { 7 } 7 };
const _: u32 = { fn helper() -> u32 { 8 } 8 };
#[derive(Clone, Debug)]
struct Derived(u32);
trait Global { fn global() -> u32; }
struct Receiver;
fn scoped_impl() {
    impl Global for Receiver { fn global() -> u32 { 9 } }
}
"""

NARROW = """
        impl Read<u8> for Visitor<u8> {
            fn required(&self) -> u32 { if self.0 > 0 { 1 } else { 0 } }
        }
"""
WIDE = """
        impl Read<u16> for Visitor<u8> {
            fn required(&self) -> u32 { 2 }
        }
        impl Read<u8> for Visitor<u16> {
            fn required(&self) -> u32 { 3 }
        }
"""
EXPECTED = {
    "Reader::run",
    "<Reader as Driver>::run::helper",
    "<Reader as Driver>::run::Read::default_value",
    "<Reader as Driver>::run::<Visitor<u8> as Read<u8>>::required",
    "<Reader as Driver>::run::<Visitor<u8> as Read<u16>>::required",
    "<Reader as Driver>::run::<Visitor<u16> as Read<u8>>::required",
    "<Reader as Driver>::run::<Visitor<u8>>::value",
    "outer",
    "outer::Local::default_value",
    "outer::{closure#0}::helper",
    "outer::helper",
    "NAMED::helper",
    "_::helper",
    "scoped_impl",
    "scoped_impl::<Receiver as Global>::global",
}


class CompilerInventoryTests(unittest.TestCase):
    def inspect(self, crate, code):
        (crate / "src").mkdir()
        (crate / "src/lib.rs").write_text(code, encoding="utf-8")
        return compile_inventory(crate, Target("local_items", "lib", "src/lib.rs", "2021"))

    def test_local_identities_survive_impl_reordering_and_line_moves(self):
        with TemporaryDirectory() as folder:
            base, head = Path(folder) / "before", Path(folder) / "after"
            base.mkdir()
            head.mkdir()
            original = self.inspect(base, SOURCE.replace("/* VISITOR_IMPLS */", NARROW + WIDE))
            updated = SOURCE.replace("/* EARLIER_IMPL */", "impl Reader { const OTHER: u32 = 0; }")
            obligation = "// formal: blocked — Check whether the input is positive. | required_case"
            narrow = NARROW.replace("fn required", obligation + "\n            fn required")
            reflowed = WIDE.replace("Read<u16> for Visitor<u8>", "Read <u16> for Visitor <u8>")
            candidate = self.inspect(head, updated.replace("/* VISITOR_IMPLS */", reflowed + narrow))
            self.assertEqual(set(original.functions), EXPECTED)
            self.assertEqual(set(candidate.functions), EXPECTED)
            self.assertEqual(original.derived, candidate.derived)
            self.assertIn(("Derived", "clone", "Clone"), candidate.derived)
            key = "<Reader as Driver>::run::<Visitor<u8> as Read<u8>>::required"
            self.assertTrue(candidate.functions[key].choice)
            self.assertNotEqual(original.functions[key].start, candidate.functions[key].start)
            self.assertEqual(original.functions[key].text, candidate.functions[key].text)

            before = marked(base, original, generate(base, original, allow_unmarked=True), base)
            after = marked(head, candidate, generate(head, candidate, allow_unmarked=True), head)
            result = compare("local-items", before, after, accepted=False)
            self.assertEqual(result["before"]["open"], 0)
            self.assertEqual(result["after"]["open"], 1)
            self.assertIn("INV-COUNT", [code for code, _ in result["errors"]])
            self.assertEqual([item["function"] for item in result["review"]], [key])
            self.assertNotIn("INV-NEW-OPEN", [code for code, _ in result["errors"]])

    def test_derive_can_use_input_span_without_hiding_a_handwritten_impl(self):
        # The compiler preserves an input token's source context on an impl
        # even when the receiver type and method belong to the expansion.
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "derive.rs").write_text("""extern crate proc_macro;
use proc_macro::TokenStream;
#[proc_macro_derive(Convert)]
pub fn convert(input: TokenStream) -> TokenStream {
    let span = input.into_iter().find(|t| t.to_string() == "Marker").unwrap().span();
    let implementation: TokenStream = "
        #[automatically_derived]
        impl From<u8> for Marker {
            fn from(_: u8) -> Marker {
                fn helper() -> Marker { Marker }
                helper()
            }
        }
    ".parse().unwrap();
    implementation.into_iter().map(|mut token| {
        if token.to_string() == "impl" || token.to_string().starts_with('{') {
            token.set_span(span);
        }
        token
    }).collect()
}
""", encoding="utf-8")
            command = ["rustc", "--crate-type", "proc-macro", "--crate-name", "conversion",
                       "--edition", "2021", "derive.rs"]
            env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
            library = subprocess.check_output([*command, "--print", "file-names"],
                                              cwd=root, env=env, timeout=30, text=True).strip()
            subprocess.run(command, cwd=root, env=env, timeout=60, check=True)
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text("""#[derive(conversion::Convert)]
pub struct Marker;
impl From<u16> for Marker {
    fn from(_: u16) -> Marker { Marker }
}
""", encoding="utf-8")
            target = Target("mixed_spans", "lib", "src/lib.rs", "2021",
                            ["--extern", f"conversion={library}"])
            inventory = compile_inventory(root, target)
            self.assertEqual(inventory.derived, {("Marker", "from", "From")})
            self.assertEqual(set(inventory.functions), {"Marker::from"})
            self.assertIn("u16", inventory.functions["Marker::from"].text)

    def test_derives_inside_macro_match_the_exact_receiver(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
macro_rules! declare {
    ($name:ident) => {
        #[derive(Clone, Debug)]
        struct $name;
        impl $name { pub fn value(&self) -> bool { true } }
    };
}
declare!(One);
declare!(
    Two
);
""")
            self.assertEqual(set(inventory.functions), {"One::value", "Two::value"})
            self.assertEqual(inventory.derived, {
                (name, method, trait) for name in ("One", "Two")
                for method, trait in (("clone", "Clone"), ("fmt", "Debug"))
            })

    def test_shared_macro_span_needs_one_exact_typed_receiver(self):
        one = Function("api.rs", 2, 2, 2, "", receiver="a::Key")
        two = Function("api.rs", 2, 2, 2, "", receiver="b::Key")
        group = [("a::Key::value", one), ("b::Key::value", two)]
        path = "lib::impl&%3::value"
        block = (':params ( (@ "src/api.rs:2:4: 2:9 (#7)" (Param :name (VarIdent "self" '
                 '(VarIdentDisambiguate RustcId 2)) :typ (Typ Decorate (TypDecoration Ref ) None '
                 '(Typ Datatype (Dt Path lib::t%b::t%Key) () ()) ) :mode Exec)) ) :outer_ret ()')
        self.assertEqual(method_target(group, block, "lib", path), [group[1]])
        for invalid in (block.replace("lib::", "other::"), block.replace("t%b", "t%c"),
                        block.replace('"self"', '"argument"'), block.replace("Param", "Other")):
            with self.assertRaisesRegex(Refusal, "ambiguous Verus function"):
                method_target(group, invalid, "lib", path)
        with self.assertRaisesRegex(Refusal, "ambiguous Verus function"):
            method_target(group + [group[1]], block, "lib", path)
        two.statement = "ensures result(self, r)"
        with self.assertRaisesRegex(Refusal, "duplicate Verus function"):
            method_target(group, block, "lib", path)

    def test_untraceable_local_macro_function_refuses_inventory(self):
        with TemporaryDirectory() as folder:
            with self.assertRaisesRegex(Refusal, "missing expansion call site for local function"):
                self.inspect(Path(folder), """
macro_rules! declare { () => { fn local() -> u32 { 1 } }; }
const _: u32 = { declare!(); local() };
pub fn visible() -> u32 { 0 }
""")
