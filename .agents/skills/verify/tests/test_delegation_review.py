"""Check the evidence for calls into a verified core."""

from dataclasses import replace
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from audit import WRAPPER
from inventory import Function, Inventory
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
