"""Use pinned rustc and rustdoc to check block-local function ownership."""

import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

from audit import audit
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

    def test_marker_before_attribute_ending_on_function_line(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
// Projection — Preserve the input.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures equivalent(
    r, input,
)))] pub fn copy(input: u8) -> u8 { input } pub fn other() {}

// Rule — Read the count.
#[doc = "Résumé"] #[inline] pub fn count() -> u8 { 1 }
""")
            functions = inventory.functions
            self.assertIn("Projection — Preserve the input.", functions["copy"].docs)
            self.assertNotIn("Projection", functions["other"].docs)
            self.assertIn("Rule — Read the count.", functions["count"].docs)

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

    def test_parameter_constant_spelling_does_not_change_disposition(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
#![allow(dead_code, non_upper_case_globals)]
const contains: () = ();
const renamed: () = ();
// formal: blocked — Match the supplied pattern. | Test::unit
fn pattern(contains: (), (left, right): (u8, u8), input: u8) -> u8 { input }
fn other(renamed: (), (left, right): (u8, u8), input: u8) -> u8 { input }
""")
            function = inventory.functions["pattern"]
            other = inventory.functions["other"]
            self.assertEqual(function.parameters, ("", "", "input"))
            self.assertEqual(other.parameters, function.parameters)
            self.assertFalse(function.choice)
            self.assertFalse(other.choice)
            self.assertIn("formal: blocked — Match the supplied pattern. | Test::unit", function.docs)

    def test_no_decision_wrappers_use_resolved_methods_and_explicit_enum_tags(self):
        with TemporaryDirectory() as folder:
            crate = Path(folder)
            inventory = self.inspect(crate, """
#![allow(dead_code)]
struct Bud(bool);
impl Bud {
    fn contains(&self) -> bool { self.0 }
    fn stem_fits(&self) -> bool { self.0 }
    fn borrowed(&self) -> &bool { &self.0 }
    fn ready(&self) -> bool { self.0 == true }
}
trait Gauge { fn measure(&self) -> bool; }
impl Gauge for Bud { fn measure(&self) -> bool { self.0 } }
// formal: no decision — Return the stored readiness flag.
fn original(bud: &Bud) -> bool { bud.contains() }
// formal: no decision — Return the stored readiness flag.
fn renamed(bud: &Bud) -> bool { bud.stem_fits() }
struct Planter { bud: Bud }
fn carry(value: &bool) -> &bool { value }
// formal: no decision — Borrow the flag from a stored field.
fn borrowed(planter: &Planter) -> &bool { carry(planter.bud.borrowed()) }
enum Growth { Root, Shoot }
// formal: no decision — Encode each variant as its fixed tag.
fn tag(growth: Growth) -> &'static str {
    match growth { Growth::Root => "root", Growth::Shoot => "shoot" }
}
fn compares(bud: &Bud) -> bool { bud.ready() }
fn qualified(bud: &Bud) -> bool { Bud::ready(bud) }
fn slice(values: &[u8], value: &u8) -> bool { values.contains(value) }
fn qualified_slice(values: &[u8], value: &u8) -> bool { <[u8]>::contains(values, value) }
fn dispatch(gauge: &dyn Gauge) -> bool { gauge.measure() }
fn generic<G: Gauge>(gauge: &G) -> bool { gauge.measure() }
struct Wrapper(Bud);
impl std::ops::Deref for Wrapper {
    type Target = Bud;
    fn deref(&self) -> &Bud {
        if !self.0.0 { panic!("unavailable") }
        &self.0
    }
}
fn adjusted(wrapper: &Wrapper) -> bool { wrapper.contains() }
fn branch(bud: &Bud, active: bool) -> bool { if active { bud.contains() } else { false } }
fn repeat(bud: &Bud) -> bool { loop { break bud.contains(); } }
fn guarded(growth: Growth, ready: bool) -> &'static str {
    match growth { Growth::Root if ready => "live", Growth::Root => "root",
                   Growth::Shoot => "shoot" }
}
fn wildcard(growth: Growth) -> &'static str {
    match growth { Growth::Root => "root", _ => "shoot" }
}
""")
            audit(inventory, generate(crate, inventory, allow_unmarked=True, package_name="local-items"))
            for name in ("compares", "qualified", "slice", "qualified_slice", "dispatch", "generic",
                         "adjusted", "branch", "repeat", "guarded", "wildcard"):
                with self.subTest(name=name):
                    self.assertTrue(inventory.functions[name].choice)

    def test_no_decision_refuses_same_spelling_on_another_receiver_and_match_effects(self):
        with TemporaryDirectory() as folder:
            crate = Path(folder)
            inventory = self.inspect(crate, """
#![allow(dead_code)]
mod west {
    pub struct Tile(pub u16);
    impl Tile {
        pub fn contains(&self) -> u16 { self.0 }
        pub fn edge_fits(&self) -> u16 { self.0 }
    }
}
mod east {
    pub struct Tile(pub u16);
    impl Tile {
        pub fn edge_fits(&self) -> u16 { if self.0 > 4 { self.0 } else { 0 } }
    }
}
// formal: no decision — Carry the stored reading.
fn original(tile: &west::Tile) -> u16 { tile.contains() }
// formal: no decision — Carry the stored reading.
fn renamed(tile: &west::Tile) -> u16 { tile.edge_fits() }
enum Layer { Sand, Silt }
// formal: no decision — Encode each variant as its fixed number.
fn tag(layer: Layer) -> u16 { match layer { Layer::Sand => 17, Layer::Silt => 73 } }
// formal: no decision — Carry the stored reading.
fn decision(tile: &east::Tile) -> u16 { tile.edge_fits() }
enum Detail { Number(u16), Blank }
fn payload(value: Detail) -> u16 {
    match value { Detail::Number(0) => 17, Detail::Number(_) => 18, Detail::Blank => 73 }
}
fn computed(layer: Layer) -> u16 {
    fn hidden() -> u16 { 17 }
    match layer { Layer::Sand => hidden(), Layer::Silt => 73 }
}
enum Coating { Dry, Wet }
impl Drop for Coating {
    fn drop(&mut self) { if matches!(self, Coating::Dry) { std::hint::black_box(42); } }
}
fn borrowed(value: &Coating) -> u16 { match value { Coating::Dry => 17, Coating::Wet => 73 } }
fn consuming(value: Coating) -> u16 { match value { Coating::Dry => 17, Coating::Wet => 73 } }
""")
            rows = generate(crate, inventory, allow_unmarked=True, package_name="local-items")
            with self.assertRaisesRegex(Refusal, r"if branch in .*edge_fits called at .* in no decision row decision") as caught:
                audit(inventory, rows)
            self.assertEqual(caught.exception.code, "INV-DECISION")
            for name in ("original", "renamed", "tag", "borrowed"):
                with self.subTest(name=name):
                    self.assertFalse(inventory.functions[name].choice)
            for name in ("payload", "computed", "consuming"):
                with self.subTest(name=name):
                    self.assertTrue(inventory.functions[name].choice)

    def test_no_decision_distinguishes_call_evidence_from_control_flow(self):
        examples = {
            "if x.is_empty() { 1 } else { 2 }": ("INV-DECISION", "branch"),
            "x.as_bytes().len()": ("INV-CALL", "body"),
            "read(x)": ("INV-CALL", "target"),
            "let f = read; f(x)": ("INV-CALL", "target"),
            "score(x)": ("INV-DECISION", "if branch in score called at"),
            "(x != x) as usize": ("INV-DECISION", "comparison"),
            "read(x) + x.len()": ("INV-CALL", "unresolved call target at src/lib.rs:6:1, no concrete callee body"),
            "x.len() + read(x)": ("INV-CALL", "at src/lib.rs:6:3, unresolved call target at src/lib.rs:6:11"),
            "read(x) + read(x)": ("INV-CALL", "at src/lib.rs:6:1, unresolved call target at src/lib.rs:6:11"),
        }
        for expression, (code, detail) in examples.items():
            with self.subTest(expression=expression), TemporaryDirectory() as folder:
                crate = Path(folder)
                inventory = self.inspect(crate, """
#![allow(dead_code, unused_variables)]
fn score(value: &str) -> usize { if value.is_empty() { 1 } else { 2 } }
// formal: no decision — Project the stored length.
fn size(x: &str, read: fn(&str) -> usize) -> usize {
""" + expression + "\n}\n")
                rows = generate(crate, inventory, allow_unmarked=True, package_name="local-items")
                with self.assertRaises(Refusal) as caught:
                    audit(inventory, rows)
                self.assertEqual(caught.exception.code, code)
                self.assertIn("size", str(caught.exception))
                self.assertIn(detail, str(caught.exception))
                if code == "INV-CALL":
                    self.assertNotIn("branch", str(caught.exception))

    def test_chained_calls_use_the_callee_locations_in_the_macro_source(self):
        with TemporaryDirectory() as folder:
            crate = Path(folder)
            (crate / "src").mkdir()
            (crate / "src/length.rs").write_text("""macro_rules! length {
    ($x:expr) => {
        $x.trim().len()
    };
}
""", encoding="utf-8")
            (crate / "src/lib.rs").write_text("""#[macro_use]
mod length;
// formal: no decision — Project the length.
pub fn size(value: &str) -> usize { length!(value) }
""", encoding="utf-8")
            inventory = compile_inventory(crate, Target("locations", "lib", "src/lib.rs", "2021"))
            rows = generate(crate, inventory, package_name="locations")
            with self.assertRaises(Refusal) as caught:
                audit(inventory, rows)
            self.assertEqual(caught.exception.code, "INV-CALL")
            self.assertEqual(inventory.functions["size"].call_gaps, (
                "no concrete callee body for this dispatch at src/length.rs:3:12",
                "no concrete callee body for this dispatch at src/length.rs:3:19",
            ))

    def test_gap_order_follows_the_expanded_expression_across_files(self):
        with TemporaryDirectory() as folder:
            crate = Path(folder)
            (crate / "src").mkdir()
            (crate / "src/wrap.rs").write_text("""macro_rules! use_input {
    ($f:expr, $arg:expr) => { $f($arg) };
}
""", encoding="utf-8")
            (crate / "src/lib.rs").write_text("""#[macro_use]
mod wrap;
pub fn first(x: &str, f: fn(&str) -> usize) -> usize {
    use_input!(f, x) + x.len()
}
pub fn last(x: &str, f: fn(&str) -> usize) -> usize {
    x.len() + use_input!(f, x)
}
""", encoding="utf-8")
            inventory = compile_inventory(crate, Target("file_order", "lib", "src/lib.rs", "2021"))
            callback = "unresolved call target at src/wrap.rs:2:31"
            method = "no concrete callee body for this dispatch at src/lib.rs:"
            self.assertEqual(inventory.functions["first"].call_gaps, (callback, method + "4:26"))
            self.assertEqual(inventory.functions["last"].call_gaps, (method + "7:7", callback))

    def test_call_spelling_preserves_the_need_for_data_only_evidence(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
#![allow(dead_code)]
struct Item(u8);
impl Item {
    fn new(value: u8) -> Self { Self(value) }
    fn value(&self) -> u8 { self.0 }
    fn contains(&self) -> bool { self.0 <= 3 }
    fn check(value: u8) -> bool { value <= 3 }
    fn configured() -> bool { core::hint::black_box(2) <= 3 }
}
trait Check {
    fn check(&self) -> bool;
    fn configured() -> bool { true }
}
impl Check for Item {
    fn check(&self) -> bool { self.contains() }
    fn configured() -> bool { Self::configured() }
}
mod validation {
    pub fn check(value: u8) -> bool { value <= 3 }
}
fn carry<T>(value: T) -> T { value }
fn literal() -> u8 { 3 }
fn discard<T>(_value: T) -> u8 { 3 }
fn plain(value: u8) -> Item { Item(value) }
fn constructor(value: u8) -> Item { Item::new(value) }
fn literal_wrapper() -> u8 { literal() }
fn discard_wrapper(value: String) -> u8 { discard(value) }
fn data_only(item: &Item) -> u8 { carry(item.value()) }
fn data_item(item: &Item) -> u8 { let call = Item::value; call(item) }
fn static_call(value: u8) -> bool { Item::check(value) }
fn zero_argument() -> bool { Item::configured() }
fn qualified(item: &Item) -> bool { <Item as Check>::check(item) }
fn qualified_static() -> bool { <Item as Check>::configured() }
fn abstract_static<T: Check>() -> bool { T::configured() }
fn free_call(value: u8) -> bool { validation::check(value) }
fn method_item(item: &Item) -> bool { let call = Item::contains; call(item) }
fn pointer(item: &Item) -> bool { let call: fn(&Item) -> bool = Item::contains; call(item) }
fn unknown(call: fn(&Item) -> bool, item: &Item) -> bool { call(item) }
fn callback(call: impl Fn(&Item) -> bool, item: &Item) -> bool { call(item) }
fn closure(value: u8) -> bool { (|| value <= 3)() }
fn result_reborrow(value: &str) -> &[u8] { value.as_bytes() }
fn opaque() -> String { String::new() }
""")
            for name in ("plain", "constructor", "literal_wrapper", "data_only", "data_item"):
                with self.subTest(name=name):
                    self.assertFalse(inventory.functions[name].choice)
            for name in ("discard_wrapper", "static_call", "zero_argument", "qualified", "qualified_static",
                         "abstract_static", "free_call", "method_item", "pointer", "unknown",
                         "callback", "closure", "result_reborrow", "opaque"):
                with self.subTest(name=name):
                    self.assertTrue(inventory.functions[name].choice)

    def test_compiler_inserted_operator_calls_and_getter_receiver_ownership(self):
        with TemporaryDirectory() as folder:
            inventory = self.inspect(Path(folder), """
#![allow(dead_code)]
struct Reading(u32);
impl Reading {
    fn stored(&self) -> u32 { self.0 }
}
impl Drop for Reading {
    fn drop(&mut self) { if self.0 == 0 { std::hint::black_box(1); } }
}
struct BoxedReading(Reading);
struct Plain(u32);
impl Plain {
    fn stored(&self) -> u32 { self.0 }
}
fn borrowed(value: &Reading) -> u32 { value.stored() }
fn owned(value: Reading) -> u32 { value.stored() }
fn plain_owned(value: Plain) -> u32 { value.stored() }
fn with_promotion(value: &Plain) -> u32 { let _reference = &12; value.stored() }
fn borrowed_field(value: &BoxedReading) -> u32 { value.0.stored() }
fn owned_field(value: BoxedReading) -> u32 { value.0.stored() }
fn local_borrow(value: Reading) -> u32 { let local = &value; local.stored() }
fn caller_drop(value: &Reading, _owned: Reading) -> u32 { value.stored() }
fn explicit_borrowed(value: &Reading) -> u32 { Reading::stored(value) }
fn explicit_owned(value: Reading) -> u32 { Reading::stored(&value) }
async fn async_borrowed(value: &Reading) -> u32 { value.stored() }
async fn async_owned(value: Reading) -> u32 { value.stored() }

struct Counter(u32);
impl std::ops::Add for Counter {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        if self.0 > rhs.0 { self } else { rhs }
    }
}
impl std::ops::Index<usize> for Counter {
    type Output = u32;
    fn index(&self, i: usize) -> &u32 {
        if i == 0 { &self.0 } else { &0 }
    }
}
impl std::ops::Neg for Counter {
    type Output = Self;
    fn neg(self) -> Self { if self.0 > 0 { Counter(0) } else { self } }
}
fn add_operator(a: Counter, b: Counter) -> Counter { a + b }
fn index_operator(a: &Counter) -> u32 { a[0] }
fn neg_operator(a: Counter) -> Counter { -a }
async fn async_neg_operator(a: Counter) -> Counter { -a }
fn qualified_add(a: Counter, b: Counter) -> Counter { std::ops::Add::add(a, b) }
fn qualified_index(a: &Counter) -> u32 { *std::ops::Index::index(a, 0) }
fn plain_add(a: u32, b: u32) -> u32 { a + b }
fn plain_index(a: &[u32; 2]) -> u32 { a[0] }
fn plain_neg(a: i32) -> i32 { -a }
fn comparison(a: u32, b: u32) -> bool { a < b }
fn branch(a: bool) -> u32 { if a { 1 } else { 0 } }
fn loop_once() { loop { break; } }
fn opaque(value: &str) -> usize { value.len() }
""")
            for name in ("borrowed", "borrowed_field", "explicit_borrowed", "plain_owned", "with_promotion",
                         "async_borrowed", "plain_add", "plain_index", "plain_neg"):
                with self.subTest(name=name):
                    self.assertFalse(inventory.functions[name].choice)
            for name in ("owned", "owned_field", "local_borrow", "caller_drop", "explicit_owned", "async_owned",
                         "add_operator", "index_operator", "neg_operator", "async_neg_operator", "qualified_add",
                         "qualified_index", "comparison", "branch", "loop_once", "opaque"):
                with self.subTest(name=name):
                    self.assertTrue(inventory.functions[name].choice)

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
            self.assertEqual(result["after"]["open"], 0)
            self.assertEqual(result["before"]["unproved"], result["after"]["unproved"])
            self.assertEqual(result["errors"], [
                ("INV-UNMARKED", "local-items Reader::run: changed function is unmarked"),
            ])
            self.assertEqual([(item["function"], item["kind"]) for item in result["review"]],
                             [(key, "unmarked to blocked")])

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
macro_rules! declare { () => { const fn local() -> u32 { 1 } }; }
const _: u32 = { declare!(); local() };
pub fn visible() -> u32 { 0 }
""")
