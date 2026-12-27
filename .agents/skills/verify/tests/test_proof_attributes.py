"""Keep a complete source contract at the typed Verus call site."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from generate import generate
from inventory import Function, Inventory, conditions, source_annotations, source_markers
from refusals import Refusal
from review import Review


ATTRIBUTE = """#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures keep(
    r, [value, (value + 1)][0],
)))]"""


class ProofAttributes(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        (self.root / "src").mkdir()
        (self.root / "formal/client").mkdir(parents=True)
        (self.root / "formal/client/client.rs").write_text(
            "assert(keep(r, value)); // checks keep with caller in round_trip\n")

    def read(self, prefix, attribute=ATTRIBUTE):
        body = "pub fn copy(value: u8) -> u8 { value }"
        text = prefix + attribute + "\n" + body
        (self.root / "src/lib.rs").write_text(text)
        lines = text.splitlines()
        start = len(lines)
        site = next(i for i, line in enumerate(lines, 1) if "keep(" in line)
        fn = Function("lib.rs", start, start, start, body)
        source_markers(fn, source_annotations(text))
        # Only the span and direct-call parts consumed by conditions().
        log = (f'\n(@ "src/lib.rs:{start}:1" (Function :name (Fun :path sample::copy ) '
               f':ensure ( tuple ((@@ "src/lib.rs:{site}:1" (> Call :target '
               'CallTargetKind Static ) (Fun :path sample::keep ) ) :returns )')
        inv = conditions(self.root / "src", Inventory({"copy": fn}), log, "sample")
        return fn, generate(self.root, inv, package_name="sample")[0]

    def test_keeps_whole_statement_and_rule(self):
        fn, row = self.read("// Rule — Preserve the input.\n")
        self.assertEqual(row["decision"], "Preserve the input.")
        self.assertEqual(fn.statement, ATTRIBUTE)
        self.assertEqual(row["kind"], "deciding")

    def test_projection_skips_whole_adjacent_attributes(self):
        prefix = ('// Projection — Return the field.\n'
                  '#[doc = r#"a ] )\n// Rule — Inside a string."#]\n'
                  '#[allow( /* ] /* ) */ */ dead_code,\n unused_variables)]\n')
        fn, row = self.read(prefix)
        self.assertEqual(row["kind"], "no decision")
        self.assertEqual(row["decision"], "Return the field.")
        self.assertNotIn("Inside a string", fn.docs)

    def test_does_not_cross_a_gap_or_item(self):
        for separator in ("\n", "fn other() {}\n", "#[inline] fn other() {}\n"):
            with self.subTest(separator=separator):
                fn, _ = self.read("// Projection — Other item.\n" + separator)
                self.assertNotIn("Other item", fn.docs)

    def test_later_line_changes_require_review(self):
        prefix = "// Rule — Preserve the input.\n"
        before, old = self.read(prefix)
        after, new = self.read(prefix, ATTRIBUTE.replace("+ 1", "+ 2"))
        review = Review()
        controls = review.compare(self.root, self.root, Inventory({"copy": after}), Inventory({"copy": before}),
                                  [new], [old], package_name="sample", root=self.root, previous_root=self.root)
        self.assertEqual(controls, {"keep"})
        entry, = [item for item in review.entries if item["kind"] == "statement"]
        self.assertEqual(entry["code"], "RULE-CHANGED")
        self.assertIn("+ 1", entry["old"])
        self.assertIn("+ 2", entry["new"])

    def test_checks_later_lines_for_unsupported_statements(self):
        for change in ("true", "false", "/* hidden */ value", "value // comment\n"):
            with self.subTest(change=change):
                with self.assertRaises(Refusal) as cm:
                    self.read("", ATTRIBUTE.replace("value + 1", change))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_precondition_is_part_of_the_registered_attribute(self):
        def precondition(condition):
            return ATTRIBUTE.replace("ensures keep", f"requires {condition},\n    ensures keep")

        named = precondition("callbacks_ready(value)")
        fn, _ = self.read("// Rule — Preserve the input.\n", named)
        self.assertEqual(fn.statement, named)
        for condition in ("first.ensures((), true)", "first.ensures((), false)",
                          "/* required */ ready(value)", "ready(value) // input\n"):
            with self.subTest(condition=condition):
                with self.assertRaises(Refusal) as cm:
                    self.read("", precondition(condition))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_site_can_be_on_an_interior_line(self):
        attr = ATTRIBUTE.replace("ensures keep", "ensures\n    keep")
        fn, row = self.read("// Rule — Keep it.\n", attr)
        self.assertEqual(fn.statement, attr)
        self.assertEqual(fn.line, 3)
        self.assertEqual(row["decision"], "Keep it.")

    def test_single_line_is_unchanged(self):
        attr = ATTRIBUTE.replace("\n", "")
        fn, row = self.read("// Rule — Keep it.\n", attr)
        self.assertEqual((fn.statement, row["decision"]), (attr, "Keep it."))

    def test_multiple_attributes_on_one_line(self):
        _, row = self.read("// Projection — Return the value.\n#[inline] #[must_use]\n")
        self.assertEqual(row["kind"], "no decision")

    def test_trailing_comment_does_not_disappear(self):
        with self.assertRaises(Refusal) as cm:
            self.read("", ATTRIBUTE.replace("\n", "") + " // annotation")
        self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_conflicting_markers_still_fail(self):
        with self.assertRaises(Refusal) as cm:
            self.read("// Rule — First.\n#[inline]\n// Projection — Second.\n")
        self.assertEqual(cm.exception.code, "INV-MARKER")
