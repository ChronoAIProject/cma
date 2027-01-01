"""Require exact named architect evidence for released self-comparison reviews."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from context import Checkout
from delegation_receipts import (DELEGATION_RECEIPTS, FIELDS, apply, crate_fingerprint,
                                 delegation_fingerprint, product_fingerprint)
from refusals import Refusal
from scope import Selection


class ReceiptFixture:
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


class DelegationReceiptTests(ReceiptFixture, unittest.TestCase):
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


class ScopedDelegationReceiptTests(ReceiptFixture, unittest.TestCase):
    def setUp(self):
        super().setUp()
        self.packages = {}
        for name in ("sample", "helper", "unrelated"):
            manifest = self.checkout.api / "crates" / name / "Cargo.toml"
            manifest.parent.mkdir(exist_ok=True)
            manifest.write_text(f'[package]\nname = "{name}"\n', encoding="utf-8")
            self.commit(manifest)
            self.packages[name] = {"manifest_path": str(manifest)}
        self.other = self.checkout.api / "crates/unrelated/src/lib.rs"
        self.other.parent.mkdir()
        self.other.write_text("fn unrelated() {}\n", encoding="utf-8")
        self.commit(self.other)
        self.lock = self.checkout.api / "Cargo.lock"
        self.lock.write_text('''version = 4
[[package]]
name = "sample"
version = "1"
dependencies = ["helper"]
[[package]]
name = "helper"
version = "1"
dependencies = ["external 1.2.3"]
[[package]]
name = "external"
version = "1.2.3"
source = "registry+https://example.invalid/index"
checksum = "original"
[[package]]
name = "external"
version = "2.3.4"
source = "registry+https://example.invalid/index"
checksum = "unrelated"
''', encoding="utf-8")
        source = self.commit(self.lock)
        product = crate_fingerprint(self.checkout, source, "sample", self.packages)
        self.scoped = dict(self.capture, source=source, product=product)
        self.write_rows(self.scoped)
        self.peer = self.commit(self.registry)

    def read(self, *entries, selection=None):
        return apply(self.checkout, selection or self.selection(), list(entries), packages=self.packages)

    def test_unrelated_merge_and_unselected_version_retain_the_exact_route(self):
        self.other.write_text("fn unrelated() { new_call(); }\n", encoding="utf-8")
        self.commit(self.other)
        self.lock.write_text(self.lock.read_text().replace('"unrelated"', '"unselected"'))
        self.commit(self.lock)
        self.assertEqual(self.read(self.entry), ([], [self.scoped]))
        self.assertEqual(self.read(self.entry, selection=self.selection(self.checkout.tree(self.peer))),
                         ([self.entry], []))

    def test_changed_routes_and_new_callers_remain_for_review(self):
        findings = [
            dict(self.entry, function="another"),
            dict(self.entry, old="changed caller", new="changed caller"),
            dict(self.entry, new="changed callee"),
            dict(self.entry, kind="new classification"),
        ]
        self.assertEqual(self.read(self.entry, *findings), (findings, [self.scoped]))

    def test_classified_caller_must_be_tracked_by_its_own_package(self):
        for file in ("api/crates/unrelated/src/lib.rs", "api/crates/sample/src/gone.rs",
                     "api/crates/sample/../unrelated/src/lib.rs"):
            with self.subTest(file=file):
                entry = dict(self.entry, file=file)
                self.write_rows(dict(self.scoped, file=file, delegation=delegation_fingerprint(entry)))
                self.commit(self.registry)
                self.assertEqual(self.read(entry), ([entry], []))

    def test_changes_to_caller_helper_and_workspace_reopen_the_route(self):
        for name in ("api/crates/sample/src/lib.rs", "api/crates/sample/src/macro.rs",
                     "api/crates/helper/src/lib.rs", "api/Cargo.toml", "api/rust-toolchain.toml",
                     "api/.cargo/config.toml"):
            with self.subTest(name=name):
                path = self.checkout.root / name
                path.parent.mkdir(exist_ok=True, parents=True)
                path.write_text("changed\n", encoding="utf-8")
                self.commit(path)
                self.assertEqual(self.read(self.entry), ([self.entry], []))
                self.checkout.git("reset", "--hard", self.peer)

    def test_lock_change_in_transitive_dependency_keeps_the_review(self):
        self.lock.write_text(self.lock.read_text().replace('"original"', '"changed"'))
        self.commit(self.lock)
        self.assertEqual(self.read(self.entry), ([self.entry], []))

    def test_ambiguous_locked_dependency_refuses(self):
        self.lock.write_text(self.lock.read_text().replace('"external 1.2.3"', '"external"'))
        self.commit(self.lock)
        with self.assertRaisesRegex(Refusal, "Ambiguous Cargo.lock dependency"):
            self.read(self.entry)

    def test_unknown_local_dependency_refuses(self):
        del self.packages["helper"]
        with self.assertRaisesRegex(Refusal, "Unclassified path packages"):
            self.read(self.entry)

    def test_absent_workspace_context_releases_nothing(self):
        self.assertEqual(apply(self.checkout, self.selection(), [self.entry]), ([self.entry], []))

    def test_uncommitted_caller_keeps_the_review(self):
        self.file.write_text("fn route() { foreign_core(); }\n", encoding="utf-8")
        self.assertEqual(self.read(self.entry), ([self.entry], []))
