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
    def inspect(self, crate, code, args=()):
        (crate / "src").mkdir()
        (crate / "src/lib.rs").write_text(code, encoding="utf-8")
        return compile_inventory(crate, Target("local_items", "lib", "src/lib.rs", "2021", list(args)))

    def test_parameter_projection_requires_a_plain_binding_in_the_function_body(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
#![allow(dead_code)]
enum Flag { Unit }
use Flag::Unit as Alias;
const CONSTANT: () = ();
struct Marker;
fn alias(Alias: Flag) -> bool { true }
fn constant(CONSTANT: ()) -> bool { true }
fn unit(Marker: Marker) -> bool { true }
fn ordinary(input: u8, mut other: u8, r#type: u8, _: u8, (left, right): (u8, u8)) -> u8 {
    other += input;
    (|nested| nested)(other + r#type + left + right)
}
trait Example {
    fn supplied(&self, input: u8) -> u8 { (|nested| nested)(input) }
}
""")
            functions = inventory.functions
            self.assertEqual(functions["alias"].parameters, ("",))
            self.assertEqual(functions["constant"].parameters, ("",))
            self.assertEqual(functions["unit"].parameters, ("",))
            self.assertEqual(functions["ordinary"].parameters, ("input", "other", "r#type", "", ""))
            self.assertEqual(functions["Example::supplied"].parameters, ("self", "input"))

    def test_impl_parameter_projection_uses_the_owning_body(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
#![allow(dead_code, unused_mut)]
struct Receiver;
impl Receiver {
    fn simple(&self, input: u8) -> u8 { input }
    fn associated(mut input: u8) -> u8 { input }
    fn nested(&mut self, r#match: u8, (one, two): (u8, u8)) -> u8 {
        (|different| different)(r#match + one + two)
    }
}
trait Feature {
    fn required(&self, input: u8) -> u8;
}
impl Feature for Receiver {
    fn required(&self, input: u8) -> u8 { input }
}
""")
            functions = inventory.functions
            self.assertEqual(functions["Receiver::simple"].parameters, ("self", "input"))
            self.assertEqual(functions["Receiver::associated"].parameters, ("input",))
            self.assertEqual(functions["Receiver::nested"].parameters, ("self", "r#match", ""))
            self.assertEqual(functions["Receiver::required"].parameters, ("self", "input"))
            self.assertNotIn("Feature::required", functions)

    def test_parameter_pattern_preserves_choice_and_marker(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
#![allow(dead_code, non_upper_case_globals)]
const contains: () = ();
// formal: blocked — Match the supplied pattern. | Test::unit
fn pattern(contains: (), (left, right): (u8, u8), input: u8) -> u8 { input }
""")
            function = inventory.functions["pattern"]
            self.assertEqual(function.parameters, ("", "", "input"))
            self.assertTrue(function.choice)
            self.assertIn("formal: blocked — Match the supplied pattern. | Test::unit", function.docs)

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

            before = marked(base, original, generate(base, original, allow_unmarked=True, package_name="local-items"), base)
            after = marked(head, candidate, generate(head, candidate, allow_unmarked=True, package_name="local-items"), head)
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

    def test_fixed_receiver_macro_derive_has_a_different_span_from_rustdoc(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
macro_rules! declare {
    () => {
        #[derive(Clone, Debug)]
        pub struct FixedName;
    };
}
declare!();

impl std::fmt::Display for FixedName {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("fixed")
    }
}
""")
            self.assertEqual(set(inventory.functions), {"FixedName::fmt"})
            self.assertEqual(inventory.derived, {
                ("FixedName", "clone", "Clone"), ("FixedName", "fmt", "Debug"),
            })

    def test_nested_macro_cannot_hide_an_authored_impl_with_a_derive_marker(self):
        with TemporaryDirectory() as folder:
            with self.assertRaisesRegex(Refusal, "ambiguous method .*::fmt"):
                self.inspect(Path(folder), """
macro_rules! authored {
    () => {
        #[automatically_derived]
        impl std::fmt::Display for Fixed {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                if true { f.write_str("yes") } else { f.write_str("no") }
            }
        }
    };
}
macro_rules! declare {
    () => {
        #[derive(Debug)]
        pub struct Fixed;
    };
}
declare!();
macro_rules! nested_authored { () => { authored!(); }; }
nested_authored!();
pub fn visible() {}
""")

    def test_function_macro_call_site_is_insufficient_derive_evidence(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "provider.rs").write_text("""
extern crate proc_macro;
use proc_macro::TokenStream;
#[proc_macro]
pub fn authored(_: TokenStream) -> TokenStream {
    r#"
        #[automatically_derived]
        impl std::fmt::Display for Key {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("user")
            }
        }
    "#.parse().unwrap()
}
""", encoding="utf-8")
            env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
            command = ["rustc", "--crate-type", "proc-macro", "--crate-name", "provider",
                       "--edition", "2021", "provider.rs"]
            library = subprocess.check_output([*command, "--print", "file-names"],
                                              cwd=root, env=env, timeout=30, text=True).strip()
            subprocess.run(command, check=True, cwd=root, env=env, timeout=30)
            with self.assertRaisesRegex(Refusal, "ambiguous method .*::fmt"):
                self.inspect(root, "pub struct Key;\nprovider::authored!();\npub fn visible() {}\n",
                             ["--extern", f"provider={library}"])

    def test_imported_macro_uses_derive_provenance(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "provider.rs").write_text("""
#[macro_export]
macro_rules! declare {
    ($($user_impl:tt)*) => {
        #[derive(Clone, Debug)]
        pub struct Imported;
        $($user_impl)*
    };
}

#[macro_export]
macro_rules! with_marked_impl {
    () => {
        pub struct Imported;
        #[automatically_derived]
        impl std::fmt::Display for Imported {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("authored in provider")
            }
        }
    };
}
""", encoding="utf-8")
            env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
            subprocess.run(["rustc", "--crate-type", "lib", "--crate-name", "provider",
                            "--edition", "2021", "provider.rs"], check=True, cwd=root, env=env, timeout=30)
            good, marked = root / "good", root / "marked"
            good.mkdir()
            marked.mkdir()
            dependency = ["--extern", f"provider={root / 'libprovider.rlib'}"]
            inventory = self.inspect(good, """
provider::declare! {
    impl std::fmt::Display for Imported {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("authored locally")
        }
    }
}
""", dependency)
            self.assertEqual(set(inventory.functions), {"Imported::fmt"})
            self.assertEqual(inventory.derived, {
                ("Imported", "clone", "Clone"), ("Imported", "fmt", "Debug"),
            })
            with self.assertRaisesRegex(Refusal, "ambiguous method .*::fmt"):
                self.inspect(marked, "provider::with_marked_impl!();\npub fn visible() {}\n", dependency)

    def test_same_trait_spelling_in_distinct_modules_and_macro(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
#![allow(dead_code)]
mod another {
    #[derive(Debug)]
    pub struct Key;
    pub trait Debug { fn fmt(&self) -> bool; }
    impl Debug for Key {
        fn fmt(&self) -> bool { true }
    }
}
mod nested {
    pub trait Debug { fn fmt(&self) -> bool; }
    macro_rules! declare {
        ($name:ident) => {
            #[derive(Debug)]
            pub struct $name;
            impl Debug for $name {
                fn fmt(&self) -> bool { false }
            }
        };
    }
    declare!(Key);
}
""")
            self.assertEqual(set(inventory.functions), {"another::Key::fmt", "nested::Key::fmt"})
            self.assertIn("false", inventory.functions["nested::Key::fmt"].text)

    def test_ambiguous_user_methods_at_one_macro_definition_refuse_inventory(self):
        with TemporaryDirectory() as folder:
            with self.assertRaisesRegex(Refusal, "ambiguous method .*::fmt"):
                self.inspect(Path(folder), """
#![allow(dead_code)]
#[derive(Debug)]
pub struct Key;
mod left { pub trait Debug { fn fmt(&self) -> bool; } }
mod right { pub trait Debug { fn fmt(&self) -> bool; } }
macro_rules! authored {
    ($name:path, $value:literal) => {
        impl $name for Key {
            fn fmt(&self) -> bool { $value }
        }
    };
}
authored!(left::Debug, true);
authored!(right::Debug, false);
""")

    def test_generic_derive_does_not_hide_an_authored_generic_method(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
macro_rules! declare {
    () => {
        #[derive(Clone, Debug)]
        pub struct Key<T>(T);
    };
}
declare!();
impl<T> Key<T> {
    pub fn value(&self) -> bool { false }
}
""")
            self.assertEqual(set(inventory.functions), {"Key::value"})
            self.assertEqual(inventory.derived, {("Key", "clone", "Clone"), ("Key", "fmt", "Debug")})

    def test_unresolved_impl_receiver_alias_refuses_inventory(self):
        with TemporaryDirectory() as folder:
            with self.assertRaisesRegex(Refusal, "ambiguous method .*::value"):
                self.inspect(Path(folder), """
#[derive(Debug)]
pub struct Key<T>(T);
pub type Alias = Key<u8>;
impl Alias {
    pub fn value(&self) -> bool { self.0 == 1 }
}
""")

    def test_synthetic_and_blanket_impls_never_supply_derive_evidence(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
#[derive(Clone)]
pub struct Key;
impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("user")
    }
}
impl Key {
    pub fn type_id(&self) -> bool { true }
    pub fn to_string(&self) -> String { String::from("user") }
}
""")
            self.assertEqual(set(inventory.functions), {"Key::fmt", "Key::type_id", "Key::to_string"})
            self.assertEqual(inventory.derived, {("Key", "clone", "Clone")})

    def test_unresolved_authored_blanket_impl_refuses_inventory(self):
        with TemporaryDirectory() as folder:
            with self.assertRaisesRegex(Refusal, "ambiguous method .*::value"):
                self.inspect(Path(folder), """
#[derive(Debug)]
pub struct Key;
pub trait Explicit { fn value(&self) -> bool; }
impl<T> Explicit for T {
    fn value(&self) -> bool { false }
}
fn visible() {}
""")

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
