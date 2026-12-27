"""Check the body joins against output from the pinned Rust compiler."""

from io import StringIO
from pathlib import Path
import re
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from audit import audit
from cargo_inputs import Target
import inventory
from refusals import Refusal


SOURCE = """#![allow(dead_code)]
struct Sample(u8);
impl Sample {
    fn value(&self) -> u8 { self.0 }
}
struct Owned(Sample);
impl Drop for Owned {
    fn drop(&mut self) {
        if self.0.0 > 1 { std::hint::black_box(self.0.0); }
    }
}
fn borrowed(input: &Sample) -> u8 { input.value() }
async fn async_borrowed(input: &Sample) -> u8 { input.value() }
fn nested_borrowed(input: &Sample) -> impl FnOnce() -> u8 + '_ {
    move || { let local = input; local.value() }
}
async fn async_nested_borrowed() -> fn(&Sample) -> u8 { |input| input.value() }
fn sibling_drop(input: &Sample, owned: Owned)
    -> (impl FnOnce() -> u8 + '_, impl FnOnce())
{
    (move || { let local = input; local.value() }, move || { let _local = owned; })
}
async fn async_intermediate_drop(owned: Owned) -> fn(&Sample) -> u8 {
    let _local = owned;
    |input| input.value()
}
fn intermediate_drop(owned: Owned) -> impl FnOnce() -> fn(&Sample) -> u8 {
    move || {
        let _local = owned;
        |input| input.value()
    }
}
struct Flag(bool);
impl std::ops::Not for Flag {
    type Output = bool;
    fn not(self) -> bool { !self.0 }
}
async fn async_implicit(input: Flag) -> bool { !input }
fn identity(input: u8) -> u8 { input }
fn forwards(input: u8) -> u8 { identity(input) }
fn constant(input: [u8; 1]) -> u8 { let _ = const { 1_u8 }; input[0] }
"""


class InventoryBodyTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        folder = TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        crate = Path(folder.name)
        cls.src = crate / "src"
        cls.src.mkdir()
        (cls.src / "lib.rs").write_text(SOURCE)
        original = inventory.expanded

        def capture(hir, typed, src, docs, derive_spans, *, drop_free):
            cls.hir, cls.typed = hir.read(), typed.read()
            cls.docs, cls.derive_spans, cls.drop_free = docs, derive_spans, drop_free
            return original(StringIO(cls.hir), StringIO(cls.typed), src, docs, derive_spans,
                            drop_free=drop_free)

        with patch.object(inventory, "expanded", capture):
            cls.complete = inventory.compile_inventory(
                crate, Target("body_joins", "lib", "src/lib.rs", "2021", []))
        cls.records = tuple(part for part in re.split(r"(?m)(?=^DefId\()", cls.typed) if part)

    def record(self, name):
        record, = (part for part in self.records if part.splitlines()[0].endswith(f"::{name}):"))
        return record

    def local_id(self, name):
        return int(self.record(name).split(" ~ ", 1)[0].removeprefix("DefId(0:"))

    def replay(self, typed=None, drop_free=None):
        return inventory.expanded(
            StringIO(self.hir), StringIO(self.typed if typed is None else typed),
            self.src, self.docs, self.derive_spans,
            drop_free=self.drop_free if drop_free is None else drop_free,
        )

    def check_exemption(self, result, name, detail=None):
        fn = result.functions[name]
        isolated = inventory.Inventory(functions={name: fn})
        rows = [dict(function=name, file=fn.file, reason="Project data.", decision="Project data.",
                     kind="no decision", status="no decision", predicate="", client="",
                     control="", boundary="")]
        if detail:
            with self.assertRaises(Refusal) as caught:
                audit(isolated, rows)
            self.assertEqual(caught.exception.code, "INV-CALL")
            self.assertIn(detail, str(caught.exception))
        else:
            audit(isolated, rows)

    def test_intermediate_destructor_refuses_getter_exemption(self):
        for name in ("intermediate_drop", "async_intermediate_drop"):
            with self.subTest(name=name):
                self.assertIn(self.local_id(name), self.drop_free)
                self.assertNotIn(self.local_id(name + "::{closure#0}"), self.drop_free)
                self.assertIn(self.local_id(name + "::{closure#0}::{closure#0}"), self.drop_free)
                self.check_exemption(self.complete, name, "caller destruction has not been ruled out at")

    def test_missing_or_duplicate_typed_bodies_refuse_exemptions(self):
        controls = (
            ("async_implicit::{closure#0}", "async_implicit", "missing", "typed body"),
            ("{impl#0}::value", "borrowed", "duplicate", "callee body"),
            ("{impl#0}::value", "borrowed", "malformed duplicate", "callee body"),
            ("borrowed", "borrowed", "malformed duplicate", "typed body"),
            ("async_borrowed::{closure#0}", "async_borrowed", "malformed duplicate", "typed body"),
            ("identity", "forwards", "duplicate", "callee body"),
            ("identity", "forwards", "malformed duplicate", "callee body"),
            ("async_nested_borrowed::{closure#0}", "async_nested_borrowed", "missing", "typed body"),
            ("constant::{constant#0}", "constant", "missing", "typed body"),
            ("constant::{constant#1}", "constant", "missing", "typed body"),
        )
        for body, name, edit, detail in controls:
            with self.subTest(body=body, edit=edit):
                record = self.record(body)
                if edit == "missing":
                    typed = self.typed.replace(record, "", 1)
                elif edit == "duplicate":
                    typed = self.typed + record
                else:
                    typed = self.typed + record.splitlines()[0] + "\nThir {\n}\n"
                self.check_exemption(self.replay(typed), name, detail)

    def test_complete_borrowed_calls_and_data_projections_pass(self):
        for name in ("borrowed", "async_borrowed", "nested_borrowed", "async_nested_borrowed",
                     "sibling_drop", "forwards", "constant"):
            with self.subTest(name=name):
                self.check_exemption(self.complete, name)
        self.assertNotIn(self.local_id("sibling_drop::{closure#1}"), self.drop_free)
        self.check_exemption(self.complete, "async_implicit", "implicit call without projection evidence at")

    def test_getter_needs_drop_evidence_for_the_intermediate_body(self):
        name = "async_nested_borrowed"
        parent = self.local_id(name + "::{closure#0}")
        self.assertIn(parent, self.drop_free)
        self.check_exemption(self.replay(drop_free=self.drop_free - {parent}), name,
                             "caller destruction has not been ruled out at")
