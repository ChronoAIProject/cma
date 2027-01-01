"""Exercise the compiler inventory limits independently of the proof toolchain."""

import unittest

from ratchet import BLOCKED, CLAIM, EXEMPT, OPEN, PROVED, UNMARKED, WRAPPER, MarkedItem, compare


def item(status, *, known_open=False):
    return MarkedItem(status, "Reviewed source obligation.", "same", "src/lib.rs", 10, known_open)


class RatchetTests(unittest.TestCase):
    def test_inherited_unmarked_boundary_becomes_blocked_with_named_review(self):
        before = {"driver::read": item(UNMARKED), "size_limit": item(UNMARKED)}
        after = {"driver::read": item(BLOCKED), "size_limit": item(CLAIM)}
        result = compare("sample", before, after, accepted=False)

        self.assertEqual(result["errors"], [])
        self.assertEqual(result["before"], {"unmarked": 2, "open": 0, "unproved": 2})
        self.assertEqual(result["after"], {"unmarked": 0, "open": 0, "unproved": 1})
        self.assertEqual(result["review"], [{
            "code": "RULE-UNPROVED", "label": "proof-rule-change", "crate": "sample",
            "function": "driver::read", "kind": "unmarked to blocked",
            "old": f"{UNMARKED}: Reviewed source obligation.",
            "new": f"{BLOCKED}: Reviewed source obligation.",
            "file": "src/lib.rs", "line": 10,
        }])
        strict = compare("sample", before, after, accepted=True)
        self.assertEqual([code for code, _ in strict["errors"]], ["ACCEPT-OPEN"])
        self.assertEqual(strict["review"], result["review"])

    def test_new_unmarked_function_is_refused_even_if_counts_stay_equal(self):
        before = {"old_function": item(UNMARKED)}
        after = {"new_function": item(UNMARKED)}
        self.assertEqual(compare("sample", before, after, accepted=False)["errors"], [
            ("INV-UNMARKED", "sample new_function: new function is unmarked"),
        ])

    def test_closed_function_cannot_become_blocked_with_offsetting_proof(self):
        for closed in (CLAIM, PROVED, WRAPPER, EXEMPT):
            with self.subTest(closed=closed):
                before = {"regressed": item(closed), "newly_proved": item(UNMARKED)}
                after = {"regressed": item(BLOCKED), "newly_proved": item(CLAIM)}
                result = compare("sample", before, after, accepted=False)
                self.assertEqual(result["before"]["unproved"], result["after"]["unproved"])
                self.assertEqual(result["errors"], [
                    ("INV-NEW-OPEN", f"sample regressed: previously closed function became {BLOCKED}"),
                ])

    def test_rising_total_is_refused_even_when_unmarked_count_falls(self):
        before = {"read": item(EXEMPT), "write": item(EXEMPT), "size_limit": item(UNMARKED)}
        after = {"read": item(BLOCKED), "write": item(BLOCKED), "size_limit": item(CLAIM)}
        result = compare("sample", before, after, accepted=False)
        self.assertEqual([(code, detail) for code, detail in result["errors"] if code == "INV-COUNT"], [
            ("INV-COUNT", "sample: unproved functions increased from 1 to 2"),
        ])

    def test_unmarked_to_open_is_refused_at_the_same_total(self):
        before = {"read": item(UNMARKED)}
        after = {"read": item(OPEN)}
        self.assertEqual(compare("sample", before, after, accepted=False)["errors"], [
            ("INV-NEW-OPEN", "sample read: existing function became explicitly open"),
            ("INV-COUNT", "sample: open functions increased from 0 to 1"),
        ])

    def test_another_open_row_closing_cannot_offset_a_new_explicit_open_row(self):
        before = {"read": item(BLOCKED), "write": item(OPEN)}
        after = {"read": item(OPEN), "write": item(CLAIM)}
        self.assertEqual(compare("sample", before, after, accepted=False)["errors"], [
            ("INV-NEW-OPEN", "sample read: existing function became explicitly open"),
        ])

    def test_unmarked_count_cannot_rise_when_total_falls(self):
        before = {"first": item(OPEN), "second": item(BLOCKED), "third": item(EXEMPT)}
        after = {"first": item(CLAIM), "second": item(CLAIM), "third": item(UNMARKED)}
        self.assertEqual(compare("sample", before, after, accepted=False)["errors"], [
            ("INV-UNMARKED", "sample third: changed function is unmarked"),
            ("INV-COUNT", "sample: unmarked functions increased from 0 to 1"),
        ])

    def test_legacy_open_obligation_without_a_marker_is_counted_once(self):
        before = {"driver::read": item(UNMARKED, known_open=True)}
        after = {"driver::read": item(BLOCKED)}
        result = compare("sample", before, after, accepted=False)
        self.assertEqual(result["before"], {"unmarked": 1, "open": 0, "unproved": 1})
        self.assertEqual(result["after"], {"unmarked": 0, "open": 0, "unproved": 1})
