"""Check the body joins against output from the pinned Rust compiler."""

from dataclasses import replace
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
    async fn async_core_method(&self) -> u8 { identity(self.0) }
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
async fn async_core(input: u8) -> u8 { identity(input) }
async fn async_core_after_await(input: u8) -> u8 {
    let value = std::future::ready(input).await;
    identity(value)
}
async fn await_only(future: std::future::Ready<u8>) -> u8 { future.await }
async fn loop_after_await(future: std::future::Ready<u8>) -> u8 {
    let value = future.await;
    loop { break value; }
}
async fn loop_in_await_operand(future: std::future::Ready<u8>) -> u8 {
    (loop { break future; }).await
}
async fn match_after_await(future: std::future::Ready<u8>) -> u8 {
    match future.await { 0 => 1, _ => 2 }
}
async fn async_unused_closure(input: u8) -> u8 { let _ = || identity(input); input }
async fn async_unused_block(input: u8) -> u8 { let _ = async { identity(input) }; input }
fn unused_async_block(input: u8) -> u8 { let _ = async { identity(input) }; input }
fn unpolled_async_core(input: u8) -> u8 { let _ = async_core(input); input }
async fn awaited_async_core(input: u8) -> u8 { async_core(input).await }
async fn awaited_async_method(input: &Sample) -> u8 { input.async_core_method().await }
async fn await_unrelated_future(input: u8) -> u8 {
    let _ = async_core(input);
    std::future::ready(input).await
}
async fn await_wrapped_future(input: u8) -> u8 {
    std::future::IntoFuture::into_future(async_core(input)).await
}
async fn nested_async_await(input: u8) -> u8 {
    let _ = async { async_core(input).await };
    input
}
mod decoy {
    pub fn identity(input: u8) -> u8 { input }
}
fn through(input: u8) -> u8 { forwards(input) }
fn branch(input: u8) -> u8 { if input > 10 { identity(input) } else { 0 } }
fn twice(n: u8) -> u8 { let _ = identity(n); identity(n) }
fn chained(input: u8) -> u8 { through(input) }
fn repeated(input: u8) -> u8 { let _ = forwards(input); forwards(input) }
fn pair(input: u8) -> u8 { if input > 10 { identity(input) } else { decoy::identity(input) } }
fn wrong(input: u8) -> u8 { decoy::identity(input) }
fn unused(input: u8) -> u8 { let _ = || identity(input); input }
fn stored(input: u8) -> u8 { let _ = identity as fn(u8) -> u8; input }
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

        def capture(hir, typed, src, docs, derive_spans, *, drop_free, mir_calls, library_crate):
            cls.hir, cls.typed = hir.read(), typed.read()
            cls.docs, cls.derive_spans, cls.drop_free = docs, derive_spans, drop_free
            return original(StringIO(cls.hir), StringIO(cls.typed), src, docs, derive_spans,
                            drop_free=drop_free, mir_calls=mir_calls, library_crate=library_crate)

        with patch.object(inventory, "expanded", capture):
            cls.complete = inventory.compile_inventory(
                crate, Target("body_joins", "lib", "src/lib.rs", "2021", []))
        cls.records = tuple(part for part in re.split(r"(?m)(?=^DefId\()", cls.typed) if part)

    def record(self, name):
        record, = (part for part in self.records if part.splitlines()[0].endswith(f"]::{name}):"))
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

    def test_call_gap_needs_a_location_for_boundary_evidence(self):
        for body, owner in (("through", "through"), ("async_implicit::{closure#0}", "async_implicit")):
            original = self.record(body)
            fn = self.complete.functions[owner]
            self.assertTrue(fn.call_gaps and fn.call_records_complete)
            for keys, ready in (("fn_span", True), ("fn_span|span", False)):
                with self.subTest(body=body, spans=keys):
                    broken = re.sub(rf"^( +(?:{keys}): )[^\n]+,$", r"\1unavailable,", original, flags=re.MULTILINE)
                    self.assertNotEqual(broken, original)
                    checked = self.replay(self.typed.replace(original, broken)).functions[owner]
                    self.assertTrue(checked.call_gaps)
                    self.assertEqual(checked.call_records_complete, ready)

    def test_implicit_call_needs_typed_target_and_origin(self):
        # Keep the operator's location and the closure owner intact.
        original = self.record("async_implicit::{closure#0}")
        name = "async_implicit"
        complete = self.complete.functions[name]
        self.assertTrue(complete.call_gaps and complete.call_records_complete)
        for field in ("ty: FnDef(", "from_hir_call: false,"):
            with self.subTest(field=field):
                broken = original.replace("                " + field, "                unavailable: " + field)
                self.assertNotEqual(broken, original)
                partial = self.replay(self.typed.replace(original, broken)).functions[name]
                self.assertEqual(partial.call_gaps, complete.call_gaps)
                self.assertFalse(partial.call_records_complete)

    def test_unmatched_typed_call_prevents_boundary_evidence(self):
        complete = self.complete.functions["repeated"]
        self.assertTrue(complete.call_records_complete)
        self.assertEqual(len(complete.call_gaps), 2)
        # Drop only the second source call from the inventory. Both calls
        # remain in the compiler's typed body and reach the same function.
        original = inventory.call_sites

        def omit_second(*args, **kwargs):
            sites = original(*args, **kwargs)
            if len(sites) == 2 and complete.definition in sites[0]:
                return sites[:1]
            return sites

        with patch.object(inventory, "call_sites", omit_second):
            partial = self.replay().functions["repeated"]
        self.assertEqual(len(partial.call_gaps), 1)
        self.assertFalse(partial.call_records_complete)

    def test_incomplete_call_evidence_reaches_each_local_caller(self):
        original = self.record("through")
        for name in ("through", "chained"):
            self.assertTrue(self.complete.functions[name].call_records_complete)
        for field, replacement in (
            ("                ty: FnDef(", "                ty: Unknown("),
            ("span:", "unavailable:"),
        ):
            with self.subTest(field=field):
                broken = original.replace(field, replacement)
                self.assertNotEqual(broken, original)
                checked = self.replay(self.typed.replace(original, broken)).functions
                for name in ("through", "chained"):
                    self.assertTrue(checked[name].call_gaps)
                    self.assertFalse(checked[name].call_records_complete)

    def test_partial_local_callee_cannot_support_boundary_evidence(self):
        self.assertTrue(self.complete.functions["through"].call_records_complete)
        original = self.record("forwards")
        scope = original.index("region_scope: Node(", original.index("from_hir_call: true"))
        # Keep the typed scope internally consistent but detach it from the source site.
        changed = re.sub(r"Node\(\d+\)", "Node(98765)", original[scope:], count=1)
        broken = original[:scope] + re.sub(r"\.\d+\),", ".98765),", changed, count=1)
        self.assertNotEqual(original, broken)
        checked = self.replay(self.typed.replace(original, broken)).functions
        self.assertFalse(checked["forwards"].call_records_complete)
        self.assertTrue(checked["through"].call_gaps)
        self.assertFalse(checked["through"].call_records_complete)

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

    def test_explicit_calls_preserve_repeated_targets_and_source_order(self):
        functions = self.complete.functions
        checked = functions["identity"].definition
        other = functions["decoy::identity"].definition
        self.assertEqual(functions["twice"].callees, (checked, checked))
        self.assertEqual(functions["pair"].callees, (checked, other))

    def test_incomplete_typed_evidence_cannot_link_a_proof(self):
        self.check_link(self.complete, "pair")
        pair = self.record("pair")
        # Keep the call to the claimed core but lose the other branch's
        # association with the source call site.
        second = pair.index("::decoy::identity)")
        scope = pair.index("hir_id: HirId(", pair.index("from_hir_call: true", second))
        broken = pair[:scope] + pair[scope:].replace("hir_id:", "unknown:", 1)
        # Dropping an expression can leave well-formed records whose old
        # expression indices now point to themselves or beyond the body.
        core = self.record("identity")
        start = core.index("        Expr {")
        truncated = core[:start] + core[core.index("        Expr {", start + 1):]
        for name, original, replacement in (("pair", pair, broken), ("forwards", core, truncated)):
            with self.subTest(caller=name):
                self.assertNotEqual(original, replacement)
                typed = self.typed.replace(original, replacement, 1)
                self.check_link(self.replay(typed), name, refused=True)

    def test_partial_intermediate_calls_cannot_supply_proof_evidence(self):
        self.check_link(self.complete, "through")
        forward = self.record("forwards")
        # Keep the call and its target intact while changing evidence
        # for an operand, the block result or a source association.
        for stem, replacement in (
            ("fun: e1,", "fun: e3,"),
            ("fun: e1,", "missing: e1,"),
            ("block: b0,", "block: b7,"),
            ("                e5,", "                e3,"),
            ("hir_id: HirId(", "hir_id: Invalid("),
        ):
            with self.subTest(change=replacement):
                self.assertIn(stem, forward)
                typed = self.typed.replace(forward, forward.replace(stem, replacement, 1))
                self.check_link(self.replay(typed), "through", refused=True)

    def test_call_scopes_must_agree_with_their_source_nodes(self):
        pair = self.record("pair")
        scopes = re.findall(r"^                hir_id: (HirId\(.+\)),", pair, re.MULTILINE)
        first, second = scopes[0], scopes[1]
        swapped = pair.replace(first, "TEMP").replace(second, first).replace("TEMP", second)
        self.assertNotEqual(pair, swapped)
        self.check_link(self.replay(self.typed.replace(pair, swapped)), "pair", refused=True)

    def test_core_needs_a_typed_local_call_path(self):
        for name in ("forwards", "through", "branch"):
            with self.subTest(name=name):
                self.check_link(self.complete, name)
        for name in ("constant", "wrong", "unused", "stored"):
            with self.subTest(name=name):
                self.check_link(self.complete, name, refused=True)

    def test_async_core_uses_only_the_function_coroutine_for_direct_calls(self):
        for name in ("async_core", "async_core_after_await", "Sample::async_core_method"):
            with self.subTest(name=name):
                self.check_link(self.complete, name)
        for name in ("async_unused_closure", "async_unused_block", "unused_async_block"):
            with self.subTest(name=name):
                self.check_link(self.complete, name, refused=True)

        core_body = self.record("async_core::{closure#0}")
        self.check_link(self.replay(self.typed.replace(core_body, "")), "async_core", refused=True)

    def test_await_polling_is_not_a_source_loop_or_match(self):
        items = inventory.hir_items(StringIO(self.hir))
        self.assertFalse(items["await_only"].choice)
        self.assertEqual(items["await_only"].matches, 0)
        self.assertFalse(self.complete.functions["await_only"].decision)
        self.check_exemption(self.complete, "await_only", "needs call evidence")
        for name in ("loop_after_await", "loop_in_await_operand"):
            with self.subTest(name=name):
                self.assertEqual(self.complete.functions[name].decision, "loop")
        self.assertEqual(self.complete.functions["match_after_await"].decision, "match")

    def test_awaited_async_function_and_method_supply_an_indirect_proof(self):
        self.check_link(self.complete, "awaited_async_core", via="async_core")
        self.check_link(self.complete, "awaited_async_method", via="Sample::async_core_method")

    def test_await_proof_edge_requires_the_actual_call_operand(self):
        for name in ("await_unrelated_future", "await_wrapped_future", "nested_async_await"):
            with self.subTest(name=name):
                self.check_link(self.complete, name, refused=True, via="async_core")

    def test_await_proof_edge_requires_the_compiler_match_and_callee_coroutine(self):
        body = self.record("awaited_async_core::{closure#0}")
        without_await = body.replace("match_source: AwaitDesugar", "match_source: Normal")
        self.assertNotEqual(body, without_await)
        self.check_link(self.replay(self.typed.replace(body, without_await)),
                        "awaited_async_core", refused=True, via="async_core")
        body = self.record("async_core::{closure#0}")
        self.check_link(self.replay(self.typed.replace(body, "")),
                        "awaited_async_core", refused=True, via="async_core")

    def test_unpolled_async_function_cannot_supply_an_indirect_proof(self):
        self.check_link(self.complete, "unpolled_async_core", refused=True, via="async_core")

    def test_missing_or_ambiguous_intermediate_body_breaks_the_link(self):
        record = self.record("forwards")
        for typed in (self.typed.replace(record, ""), self.typed + record):
            self.check_link(self.replay(typed=typed), "through", refused=True)

    def test_call_path_cannot_cross_targets_or_loop_back(self):
        functions = self.complete.functions
        for changed in (dict(target=object()), dict(callees=(functions["through"].definition,))):
            self.check_link(self.complete, "through", refused=True,
                            intermediate=replace(functions["forwards"], **changed))

    def check_link(self, result, caller, refused=False, intermediate=None, *, via=None):
        core = replace(result.functions["identity"], statement="keeps(value)", predicate="keeps")
        functions = {caller: result.functions[caller], "identity": core}
        if caller == "through":
            via = "forwards"
        if via:
            functions[via] = intermediate or result.functions[via]
        shared = dict(file="lib.rs", reason="Preserve the input", decision="Return the input",
                      kind="deciding", client="verify_input", boundary="input_preserved")
        rows = [dict(shared, function="identity", status="proved", control="kept", predicate="keeps")]
        rows.extend(dict(shared, function=name, status="proved by core", predicate="identity", control="")
                    for name in functions if name != "identity")
        if refused:
            with self.assertRaisesRegex(Refusal, "no typed local call path") as error:
                audit(inventory.Inventory(functions=functions), rows)
            self.assertEqual(error.exception.code, "PROOF-CLAIM")
        else:
            audit(inventory.Inventory(functions=functions), rows)
