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
