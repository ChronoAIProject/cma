"""Keep named library dispositions bound to the exact blocked inventory rows."""

from contextlib import nullcontext
from dataclasses import replace
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from catalog import ACCEPTANCE, LIBRARY_BOUNDARIES, LIBRARY_FIELDS, read_library_boundaries
from generate import generate
from inventory import Function, Inventory
from proof_pipeline import Session, marked
from ratchet import BLOCKED, CLAIM, OPEN, UNMARKED, compare
from refusals import Refusal
from scope import Selection


class LibraryBoundaryTests(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.crate = self.root / "api/crates/sample"
        (self.crate / "src").mkdir(parents=True)
        path = self.crate / "src/lib.rs"
        reason = "The external formatter writes a fixed description."
        marker = f"formal: blocked — {reason} | fixed_description"
        body = "fn describe(f: &mut Formatter) { f.write_str(\"sample\"); }"
        path.write_text(f"// {marker}\n{body}\n", encoding="utf-8")
        self.inventory = Inventory({"describe": Function("lib.rs", 2, 2, 2, body, docs=marker)})
        rows = generate(self.crate, self.inventory, package_name="sample")
        self.items = marked(self.crate, self.inventory, rows, self.root)
        item = self.items["describe"]
        self.row = dict(crate="sample", function="describe", file=item.file, reason=reason,
                        fingerprint=sha256(item.fingerprint.encode("utf-8")).hexdigest(),
                        review="Carbon review 42")
        self.sidecar = self.root / LIBRARY_BOUNDARIES
        self.sidecar.parent.mkdir()
        (self.root / ACCEPTANCE).write_text(
            "crate\tboundary-test\tproved\tmodels\n"
            "sample\tcargo nextest run -p sample --test boundary --locked\t0\t-\n", encoding="utf-8")

    def write(self, *rows):
        self.sidecar.write_text(
            "\t".join(LIBRARY_FIELDS) + "\n"
            + "".join("\t".join(row[field] for field in LIBRARY_FIELDS) + "\n" for row in rows),
            encoding="utf-8")

    def test_acceptance_inventory_requires_the_exact_named_confirmation(self):
        checkout = SimpleNamespace(root=self.root, api=self.root / "api")
        packages = {"sample": {"manifest_path": str(self.crate / "Cargo.toml")}}
        selection = Selection(None, "source", [], ["sample"], ["sample"], [], True, "acceptance")
        for confirmed in (False, True):
            with self.subTest(confirmed=confirmed):
                if confirmed:
                    self.write(self.row)
                session = Session(checkout, packages, selection, "acceptance")
                self.addCleanup(session.close)
                with (patch("proof_pipeline.own_tables"),
                      patch("proof_pipeline.inspect", return_value=(self.inventory, [])),
                      patch("proof_pipeline.compare")):
                    if confirmed:
                        result = session.run("inventory")
                        measure = result["crates"]["sample"]
                        self.assertEqual(measure["after"], {"unmarked": 0, "open": 0, "unproved": 1})
                        self.assertEqual(measure["confirmed_blocked"], [self.row])
                    else:
                        with self.assertRaisesRegex(Refusal, "accepted package contains") as error:
                            session.run("inventory")
                        self.assertEqual(error.exception.code, "ACCEPT-OPEN")

    def test_source_reason_status_and_owner_must_match(self):
        self.write(self.row)
        reviewed = read_library_boundaries(self.root)["sample"]
        item = self.items["describe"]
        for changed in (
            replace(item, fingerprint="different body"),
            replace(item, reason="different reason"),
            replace(item, file="api/crates/other/src/lib.rs"),
            replace(item, status=OPEN),
            replace(item, status=UNMARKED),
        ):
            with self.subTest(changed=changed):
                rows = {"describe": changed}
                result = compare("sample", rows, rows, accepted=True, library_boundaries=reviewed)
                self.assertEqual([code for code, _ in result["errors"]], ["ACCEPT-REVIEW", "ACCEPT-OPEN"])
                self.assertEqual(result["confirmed_blocked"], [])
        self.assertEqual(compare("sample", {}, {}, accepted=True, library_boundaries=reviewed)["errors"][0][0],
                         "ACCEPT-REVIEW")

    def test_confirmation_does_not_cover_other_rows_or_reverse_a_closed_row(self):
        self.write(self.row)
        reviewed = read_library_boundaries(self.root)["sample"]
        item = self.items["describe"]
        for status in (BLOCKED, OPEN, UNMARKED):
            with self.subTest(status=status):
                rows = {**self.items, "unreviewed": replace(item, status=status)}
                result = compare("sample", rows, rows, accepted=True, library_boundaries=reviewed)
                self.assertEqual([code for code, _ in result["errors"]], ["ACCEPT-OPEN"])
        before = {"describe": replace(item, status=CLAIM), "new_proof": replace(item, status=UNMARKED)}
        after = {"describe": item, "new_proof": replace(item, status=CLAIM)}
        result = compare("sample", before, after, accepted=True, library_boundaries=reviewed)
        self.assertEqual(result["after"]["unproved"], result["before"]["unproved"])
        self.assertEqual([code for code, _ in result["errors"]], ["INV-NEW-OPEN"])
        result = compare("sample", {"describe": before["describe"]}, self.items,
                         accepted=True, library_boundaries=reviewed)
        self.assertEqual([code for code, _ in result["errors"]], ["INV-NEW-OPEN", "INV-COUNT"])

    def test_comparison_reports_a_new_confirmation_by_function(self):
        self.write(self.row)
        checkout = SimpleNamespace(root=self.root, api=self.root / "api",
                                   skill=self.root / ".agents/skills/verify")
        packages = {"sample": {"manifest_path": str(self.crate / "Cargo.toml")}}
        selection = Selection("base", "source", [], ["sample"], ["sample"], [], True, "comparison")
        old = self.root / "base"
        (old / "api/formal").mkdir(parents=True)
        (old / ACCEPTANCE).write_bytes((self.root / ACCEPTANCE).read_bytes())
        session = Session(checkout, packages, selection, "comparison")
        self.addCleanup(session.close)
        with (patch("proof_pipeline.own_tables"), patch("proof_pipeline.previous_packages", return_value={}),
              patch("proof_pipeline.snapshot", return_value=nullcontext(old))):
            session.configure()
        self.assertEqual(session.reviews, [{
            "code": "RULE-ACCEPTANCE", "crate": "sample", "function": "describe",
            "kind": "library boundary", "old": None, "new": self.row,
            "file": LIBRARY_BOUNDARIES.as_posix(), "line": 1, "label": "proof-rule-change",
        }])

    def test_invalid_or_duplicate_confirmations_are_refused(self):
        for rows in ((self.row, self.row), (dict(self.row, review=""),),
                     (dict(self.row, file="api/../outside.rs"),), (dict(self.row, fingerprint="bad"),)):
            with self.subTest(rows=rows):
                self.write(*rows)
                with self.assertRaises(Refusal) as error:
                    read_library_boundaries(self.root)
                self.assertEqual(error.exception.code, "ACCEPT-REVIEW")
