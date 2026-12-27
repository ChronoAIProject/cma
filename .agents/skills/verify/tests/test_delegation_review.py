"""Check the evidence for calls into a verified core."""

from dataclasses import replace
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from audit import WRAPPER, audit, core_edges, local_calls
from cargo_inputs import Target
from inventory import Function, Inventory, compile_inventory
from review import Review


class DelegationReview(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        self.original = Function("lib.rs", 3, 5, 3, "fn apply(n: u8) -> u8 { evaluate(n) }")

    def compare(self, old, new, *, package="example", identity="apply", status=WRAPPER):
        row = dict(function=identity, status=status, kind="deciding", predicate="evaluate",
                   decision="Apply the rule", control="", category="core", reason="Forward the input",
                   client="independent", boundary="round_trip")
        report = Review()
        report.compare(self.root / "new" / package, self.root / "old" / package,
                       Inventory({identity: new}), Inventory({identity: old}), [row], [dict(row)],
                       package_name=package, root=self.root / "new", previous_root=self.root / "old")
        return report.entries

    def test_changed_argument_requires_review(self):
        edited = replace(self.original, text="fn apply(n: u8) -> u8 { evaluate(n / 2) }")
        entry, = self.compare(self.original, edited)
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        self.assertEqual((entry["old"], entry["new"]), (self.original.text, edited.text))

    def test_changed_macro_call_includes_both_invocations(self):
        old = replace(self.original, expansion="forward!(view, input);")
        new = replace(old, expansion="forward!(view, 0);")
        entry, = self.compare(old, new, package="another-lib", identity="View::read")
        self.assertEqual((entry["crate"], entry["function"]), ("another-lib", "View::read"))
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        self.assertIn(old.expansion, entry["old"])
        self.assertIn(new.expansion, entry["new"])

    def test_unchanged_delegation_has_no_review(self):
        self.assertEqual(self.compare(self.original, replace(self.original, start=11, end=13)), [])

    def test_direct_proof_is_not_a_delegation(self):
        edit = replace(self.original, text="fn apply(n: u8) -> u8 { n }")
        self.assertEqual(self.compare(self.original, edit, status="proved"), [])

    def test_new_forwarder_requires_review_and_replays_the_core(self):
        report = Review()
        inv, rows = self.linked("first")
        selected = report.compare(self.root / "new", None, inv, Inventory(), rows, [],
                                  package_name="fixture", root=self.root, previous_root=self.root)
        entry, = (e for e in report.entries if e["kind"] == "delegation")
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        self.assertIn("apply -> first", entry["new"])
        self.assertEqual(entry["old"], "")
        self.assertEqual(selected, {"edge"})

    def linked(self, chosen, prefix=""):
        items = {}
        rows = []
        for name, calls in (("first", ("check",)), ("second", ("check",)),
                            ("check", ()), ("apply", (chosen,))):
            items[name] = replace(self.original, definition=prefix + name,
                                  callees=tuple(prefix + callee for callee in calls))
            wrapper = name == "apply"
            rows.append(dict(function=name, status=WRAPPER if wrapper else "proved",
                             kind="deciding", predicate="check" if wrapper else "matches",
                             decision="Compare values", control="edge" if name == "check" else "",
                             client="independent", boundary="round_trip"))
        return Inventory(items), rows

    def test_changed_dispatch_requires_review_even_with_identical_source(self):
        old, rows = self.linked("first")
        for chosen in ("first", "second"):
            new, _ = self.linked(chosen, prefix="renumbered.")
            report = Review()
            selected = report.compare(self.root / "new", self.root / "old", new, old, rows, rows,
                                      package_name="fixture", root=self.root, previous_root=self.root)
            if chosen == "first":
                self.assertEqual((report.entries, selected), ([], set()))
            else:
                entry, = report.entries
                self.assertEqual(entry["code"], "RULE-UNPROVED")
                self.assertIn("apply -> first", entry["old"])
                self.assertIn("second -> check", entry["new"])
                self.assertEqual(selected, {"edge"})

    def test_retained_call_does_not_hide_a_redirect_or_swap(self):
        for before, after in (
            (("first", "first"), ("first", "other")),
            (("first", "other"), ("other", "first")),
            (("first", "second"), ("second", "first")),
        ):
            with self.subTest(before=before, after=after):
                old, rows = self.linked("first")
                new, _ = self.linked("first")
                old.functions["apply"].callees = before
                new.functions["apply"].callees = after
                report = Review()
                selected = report.compare(self.root / "new", self.root / "old", new, old, rows, rows,
                                          package_name="fixture", root=self.root, previous_root=self.root)
                self.assertEqual(selected, {"edge"})
                entry, = report.entries
                self.assertEqual(entry["code"], "RULE-UNPROVED")
                self.assertNotEqual(entry["old"], entry["new"])


class CompilerDelegationReview(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))

    def compile(self, side, *, outside="core::cmp::min", helper="keep",
                tail="outside(n, 7)", owner="check", renumber=False):
        crate = self.root / side
        (crate / "src").mkdir(parents=True)
        padding = "fn padding() {}\n"
        source = f"""#![allow(dead_code, unused_imports)]
use {outside} as outside;
use {helper} as selected;
fn check(n: u8) -> u8 {{ n }}
fn alternate(n: u8) -> u8 {{ n }}
fn keep(n: u8) -> u8 {{ n }}
fn change(n: u8) -> u8 {{ n.saturating_add(1) }}
fn relay(n: u8) -> u8 {{ if n == 0 {{ selected(n) }} else {{ branch(n - 1) }} }}
fn branch(n: u8) -> u8 {{ relay(n) }}
fn apply(n: u8) -> u8 {{ let _ = check(n); {tail} }}
"""
        if renumber:
            source = source.replace("fn check", padding + "fn check")
        else:
            source += padding
        (crate / "src/lib.rs").write_text(source)
        inv = compile_inventory(crate, Target("review_fixture", "lib", "src/lib.rs", "2021"))
        # These registrations let the audit check the compiler's route.
        # The fixture runs without Verus.
        common = dict(file="lib.rs", decision="Keep the input", reason="Fixture contract",
                      category="core", client="verify_input", boundary="input_preserved",
                      kind="deciding")
        rows = []
        for name, fn in inv.functions.items():
            if name in {"check", "alternate"}:
                fn.predicate = name + "_rule"
                fn.statement = "ensures " + fn.predicate
                row = dict(common, function=name, status="proved",
                           predicate=fn.predicate, control=name + "-input")
            elif name == "apply":
                row = dict(common, function=name, status=WRAPPER, predicate=owner, control="")
            else:
                row = dict(common, function=name, status="unmarked", kind="",
                           predicate="", client="", control="", boundary="")
            rows.append(row)
        audit(inv, rows)
        return inv, rows

    def compare(self, before, after):
        original, old_rows = before
        updated, rows = after
        self.assertEqual(original.functions["apply"].text, updated.functions["apply"].text)
        report = Review()
        selected = report.compare(self.root / "new", self.root / "old", updated, original,
                                  rows, old_rows, package_name="fixture",
                                  root=self.root, previous_root=self.root)
        return report.entries, selected

    def test_outside_target_redirect_keeps_the_proof_route(self):
        old = self.compile("old")
        new = self.compile("new", outside="core::cmp::max")
        for inv, _ in (old, new):
            graph = local_calls(inv.functions)
            self.assertEqual(graph["apply"], ("check", None))
            self.assertEqual(core_edges(graph, "apply", "check"), [("apply", "check")])
        entries, selected = self.compare(old, new)
        self.assertEqual(selected, {"check-input"})
        entry, = entries
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        self.assertRegex(entry["old"],
                         r"Other calls\napply -> core::cmp::min \[\w+\] \(outside local graph\) \(call 2\)")
        self.assertRegex(entry["new"],
                         r"Other calls\napply -> core::cmp::max \[\w+\] \(outside local graph\) \(call 2\)")

    def test_side_helper_call_redirect_keeps_the_proof_route(self):
        old = self.compile("old", tail="relay(n)")
        new = self.compile("new", tail="relay(n)", helper="change")
        for inv, _ in (old, new):
            graph = local_calls(inv.functions)
            self.assertEqual(graph["apply"], ("check", "relay"))
            self.assertEqual(core_edges(graph, "apply", "check"), [("apply", "check")])
        entries, selected = self.compare(old, new)
        self.assertEqual(selected, {"check-input"})
        entry, = entries
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        self.assertIn("relay -> keep (call 1)", entry["old"])
        self.assertIn("relay -> change (call 1)", entry["new"])
        self.assertIn("branch -> relay (call 1)", entry["old"])

    def test_changed_owner_displays_both_proof_routes(self):
        old = self.compile("old", tail="alternate(n)")
        new = self.compile("new", tail="alternate(n)", owner="alternate")
        entries, selected = self.compare(old, new)
        self.assertEqual(selected, {"check-input", "alternate-input"})
        self.assertEqual([entry["kind"] for entry in entries], ["delegation", "predicate"])
        entry = entries[0]
        self.assertEqual(entry["code"], "RULE-UNPROVED")
        self.assertIn("Proof route\napply -> check", entry["old"])
        self.assertIn("Proof route\napply -> alternate", entry["new"])

    def test_call_references_survive_compiler_renumbering(self):
        old = self.compile("old", tail="relay(outside(n, 7))")
        new = self.compile("new", tail="relay(outside(n, 7))", renumber=True)
        self.assertNotEqual(old[0].functions["check"].definition,
                            new[0].functions["check"].definition)
        self.assertEqual(self.compare(old, new), ([], set()))
