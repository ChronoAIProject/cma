"""Require exact named architect evidence for released self-comparison reviews."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from context import Checkout
from delegation_receipts import DELEGATION_RECEIPTS, FIELDS, apply, delegation_fingerprint, product_fingerprint
from refusals import Refusal
from scope import Selection


class DelegationReceiptTests(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        self.checkout = Checkout(root / ".agents/skills/verify")
        self.checkout.git("init", "-q")
        self.file = root / "api/crates/sample/src/lib.rs"
        self.file.parent.mkdir(parents=True)
        self.file.write_text("fn route() { core(); }\n", encoding="utf-8")
        source = self.commit(self.file)
        self.entry = dict(crate="sample", function="route", file=self.file.relative_to(root).as_posix(),
                          code="RULE-UNPROVED", kind="delegation", old="same route", new="same route")
        self.capture = dict(crate="sample", function="route", file=self.entry["file"], source=source,
                            product=product_fingerprint(self.checkout, source),
                            delegation=delegation_fingerprint(self.entry), review="Carbon review 42")
        self.registry = root / DELEGATION_RECEIPTS
        self.registry.parent.mkdir()

    def commit(self, file):
        self.checkout.git("add", "--", file.relative_to(self.checkout.root).as_posix())
        self.checkout.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                          "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", "commit", "-qm", "Fixture")
        return self.checkout.revision("HEAD")

    def selection(self, base=None):
        head = self.checkout.revision("HEAD")
        return Selection(base or self.checkout.tree(head), head, [], ["sample"], ["sample"], [], False, "check")

    def write_rows(self, *rows):
        data = ["\t".join(FIELDS), *("\t".join(row[key] for key in FIELDS) for row in rows)]
        self.registry.write_text("\n".join(data) + "\n", encoding="utf-8")

    def test_receipt_releases_only_the_reviewed_delegation(self):
        self.write_rows(self.capture)
        head = self.commit(self.registry)
        self.assertEqual(product_fingerprint(self.checkout, head), self.capture["product"])
        findings = [
            dict(self.entry, function="another"),
            dict(self.entry, new="new outside dispatch"),
            dict(self.entry, old="different same route", new="different same route"),
            dict(self.entry, file="api/crates/sample/src/renamed.rs"),
            dict(self.entry, code="RULE-CLASSIFICATION", kind="new classification"),
        ]
        self.assertEqual(apply(self.checkout, self.selection(), [self.entry, *findings]),
                         (findings, [self.capture]))

    def test_dirty_product_tree_keeps_the_review(self):
        self.write_rows(self.capture)
        self.commit(self.registry)
        self.file.write_text("fn route() { other_core(); }\n", encoding="utf-8")
        self.assertEqual(apply(self.checkout, self.selection(), [self.entry]), ([self.entry], []))

    def test_cross_tree_and_new_product_keep_the_review(self):
        self.write_rows(self.capture)
        peer = self.commit(self.registry)
        self.file.write_text("fn route() { other_core(); }\n", encoding="utf-8")
        self.commit(self.file)
        for selection in (self.selection(self.checkout.tree(peer)), self.selection()):
            with self.subTest(base=selection.base):
                self.assertEqual(apply(self.checkout, selection, [self.entry]), ([self.entry], []))

    def test_duplicate_receipt_is_refused(self):
        self.write_rows(self.capture, self.capture)
        self.commit(self.registry)
        with self.assertRaisesRegex(Refusal, "duplicate delegation review") as failure:
            apply(self.checkout, self.selection(), [self.entry])
        self.assertEqual(failure.exception.code, "ACCEPT-REVIEW")

    def test_uncommitted_review_cannot_release_a_delegation(self):
        self.write_rows(self.capture)
        self.assertEqual(apply(self.checkout, self.selection(), [self.entry]), ([self.entry], []))
        self.commit(self.registry)
        self.write_rows(dict(self.capture, review="another review"))
        self.assertEqual(apply(self.checkout, self.selection(), [self.entry]), ([self.entry], []))
