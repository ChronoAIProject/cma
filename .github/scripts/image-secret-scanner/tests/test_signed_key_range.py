"""Exact signed-format ranges share a verifier for ELF files and regular ar members."""

from copy import deepcopy
import gzip
import json
import struct
import unittest
from unittest.mock import patch

from image_secrets import signed_key_range
from image_secrets.binary_view import TEXT_BYTES
from image_secrets.common import ScanError, digest_bytes
from image_secrets.gate import SIGNED_KEY_RANGE_ADVISORY, assess
from image_secrets.package_evidence import OMARCHY_PORTABLE_SCHEMA
from image_secrets.package_occurrences import prove_package_member
from image_secrets.package_receipt import build
from tests import fixtures
from tests import test_derived_payload as derived_tests
from tests.test_elf_nul_key_view import OFFSET, elf
from tests.test_key_marker_view import BEGIN
from tests import test_package_policy as package_tests
from tests.test_portable_nested_members import IDENTITY, NAME, installed, mtree
from tests.test_runtime_archives import ar_bytes

COMPONENT = "runtime-omarchy"
ELF_PATH = "usr/lib/libfixture.so"
AR_PATH = "usr/lib/libfixture.a"
OBJECT = "parser.o"
BODY = BEGIN + b"\0Public fixture parser diagnostic\0-----END " + b"PRIVATE KEY-----"


def relocatable(body, padding=b"", second_flags=2):
    header = b"\x7fELF\x02\x01\x01" + b"\0" * 9
    header += struct.pack("<HHIQQQIHHHHHH", 1, 62, 1, 0, 0, 64, 0, 64, 0, 0, 64, 3, 0)
    prefix = body[:len(body) // 2]
    boundary = OFFSET + len(prefix)
    sections = [
        b"\0" * 64,
        struct.pack("<IIQQQQIIQQ", 1, 1, 2, 0, OFFSET, len(prefix), 0, 0, 1, 0),
        struct.pack("<IIQQQQIIQQ", 2, 1, second_flags, 0, boundary + len(padding),
                    len(body) - len(prefix), 0, 0, 1, 0),
    ]
    return (header + b"".join(sections)).ljust(OFFSET, b"\0") + prefix + padding + body[len(prefix):]


class SignedKeyRangeTests(unittest.TestCase):
    setUp = package_tests.PackageTests.setUp
    tearDown = package_tests.PackageTests.tearDown
    scan = package_tests.PackageTests.scan
    detector_scan = package_tests.PackageTests.detector_scan
    policy = staticmethod(package_tests.PackageTests.policy)
    publish = derived_tests.DerivedPayloadTests.publish

    def subject(self, nested, *, opened=False):
        path = AR_PATH if nested else ELF_PATH
        body = (BEGIN + b"\0Public fixture diagnostics\0" + BODY) if opened else BODY
        payload = relocatable(b"\0" + body + b"\0") if nested else elf(b"\0" + body + b"\0")
        outer = ar_bytes([(OBJECT, payload), ("alternate.o", payload)]) if nested else payload
        trusted = self.root / "trusted.tar.gz"
        trusted.write_bytes(gzip.compress(fixtures.tar_bytes([(path, outer)]), mtime=0))
        package_sha = digest_bytes(trusted.read_bytes())
        package = {"name": NAME, "version": "1.0-1", "architecture": "x86_64",
                   "artifact_sha256": package_sha, "authority_type": "arch-signature", "authority_sha256": "f" * 64}
        outer_sha = digest_bytes(outer)
        package_member = prove_package_member(trusted, package_sha, "0/0", self.root)
        db = mtree(outer, path=path)
        member = {"locator": "0", "path": [OBJECT], "sha256": digest_bytes(payload)} if nested else None
        observed = body if opened else body[:-2]
        claim = {"offset": OFFSET + 1, "size": len(observed), "sha256": digest_bytes(observed),
                 "projection_sha256": digest_bytes(observed.translate(TEXT_BYTES)),
                 "candidate_sha256": digest_bytes(observed.translate(TEXT_BYTES))}
        row = {"component": COMPONENT, "platform": "linux/amd64", "path": path, "file_sha256": outer_sha,
               "package_sha256": package_sha, "package_member": package_member, "member": member, "occurrences": 1,
               "ownership": {"mtree_sha256": digest_bytes(db)}, signed_key_range.FIELD: [claim],
               "matches": [{"rule": signed_key_range.RULE, "candidate_sha256": claim["candidate_sha256"],
                            "line": None, "explanation": SIGNED_KEY_RANGE_ADVISORY,
                            "proof_sha256": signed_key_range.proof_digest(claim)}]}
        pin = {"outer_sha256": outer_sha, "package_member_locator": "0/0", "member": member,
               "mtree_sha256": digest_bytes(db), "matches": ((claim, ()),)}
        catalog = {"schema": OMARCHY_PORTABLE_SCHEMA, "scanner_manifest_sha256": package_tests.SCANNER,
                   "packages": [package], "entries": [row]}
        patched = patch.multiple(signed_key_range, PACKAGE=package,
                                 PINS={(path, member["locator"] if nested else None): pin})
        patched.start()
        self.addCleanup(patched.stop)
        return catalog, payload, outer, db

    def archive(self, path, outer, db, version="1.0-1"):
        archive = self.root / "image.tar"
        layer = fixtures.tar_bytes([*IDENTITY, (path, outer), *installed(db, version=version, path=path)])
        fixtures.oci_archive(archive, [layer])
        return archive

    def detector_identity(self, archive, catalog):
        row = catalog["entries"][0]
        report = self.detector_scan(archive, COMPONENT)
        # Partial and overlapping ranges are deliberately synthetic. Use the
        # detector's physical coordinates and its normal finding identity.
        from image_secrets.package_receipt import path_digest
        [raw] = [entry for entry in report["blocking_findings"]
                 if entry["rule"] == "content.private-key-header"
                 and entry.get("member") == (row["member"]["locator"] if row["member"] else None)]
        member = row["member"]
        path = "!".join([row["path"], *member["path"]]) if member else row["path"]
        finding = {k: v for k, v in raw.items() if k != "finding_id"}
        finding.update(rule=signed_key_range.RULE, candidate_sha256=row["matches"][0]["candidate_sha256"],
                       file_sha256=member["sha256"] if member else row["file_sha256"], path=path_digest(path))
        finding["finding_id"] = digest_bytes(json.dumps(finding, sort_keys=True, separators=(",", ":")).encode())
        # Leave other observations intact in negative checks of the resolver.
        return report, finding

    def test_exact_partial_and_inner_ranges(self):
        for nested, opened in ((False, False), (False, True), (True, False)):
            with self.subTest(nested=nested, inner=opened):
                catalog, payload, _, _ = self.subject(nested, opened=opened)
                row = catalog["entries"][0]
                file = self.root / "sample"
                file.write_bytes(payload)
                self.policy(catalog)
                self.assertEqual(signed_key_range.verify(file, b"", row), {
                    claim["candidate_sha256"]: claim for claim in row[signed_key_range.FIELD]})
                mutated = bytearray(payload)
                mutated[row[signed_key_range.FIELD][0]["offset"]] ^= 1
                file.write_bytes(mutated)
                self.assertEqual(signed_key_range.verify(file, b"", row), {})

    def test_shifted_range_other_member_and_package_are_refused(self):
        for nested in (False, True):
            catalog, _, _, _ = self.subject(nested)
            for field in ("range", "member", "archive", "package", "signature"):
                with self.subTest(nested=nested, field=field):
                    self.assert_catalog_edit_refused(catalog, field)

    def assert_catalog_edit_refused(self, catalog, field):
        wrong = deepcopy(catalog)
        row, = wrong["entries"]
        if field == "range":
            row[signed_key_range.FIELD][0]["offset"] += 1
        elif field == "member":
            original = row["member"]
            row["member"] = {"locator": "1", "path": ["alternate.o"],
                             "sha256": original["sha256"] if original else row["file_sha256"]}
        elif field == "archive":
            row["file_sha256"] = row["package_member"]["sha256"] = "9" * 64
        elif field == "package":
            wrong["packages"][0]["artifact_sha256"] = row["package_sha256"] = "9" * 64
        else:
            wrong["packages"][0]["authority_sha256"] = "9" * 64
        with self.assertRaises(ScanError):
            self.policy(wrong)

    def test_adjacent_readonly_sections_require_bounded_zero_padding(self):
        for pad, second_flags, accepted in (
            (b"\0\0", 2, True),
            (b"\0x", 2, False),
            (b"\0" * 8, 2, False),
            (b"\0\0", 3, False),
        ):
            with self.subTest(padding=pad, flags=second_flags):
                data = relocatable(BODY, pad, second_flags)
                self.assertEqual(signed_key_range.readonly_sections(data, OFFSET, len(data)), accepted)

    def test_reopens_ar_and_receipt_keeps_every_other_finding(self):
        catalog, _, outer, db = self.subject(True)
        row, = catalog["entries"]
        archive = self.archive(row["path"], outer, db)
        report, finding = self.detector_identity(archive, catalog)
        report["findings"].append(finding)
        section = build(archive, self.root, report, COMPONENT, self.policy(catalog))
        [receipt] = section["entries"]
        self.assertEqual(receipt["finding_id"], finding["finding_id"])
        self.assertTrue(signed_key_range.receipt_valid(receipt, report["archive_sha256"]))
        assess(report, "credential", verified_package_decisions={finding["finding_id"]: SIGNED_KEY_RANGE_ADVISORY})
        self.assertTrue(report["blocking_findings"])
        for field in ("member", "outer_file_sha256", "file_sha256", "path_digest"):
            with self.subTest(field=field):
                self.assertFalse(signed_key_range.receipt_valid(dict(receipt, **{field: "9" * 64}),
                                                               report["archive_sha256"]))
        wrong_owner = self.archive(row["path"], outer, db, version="1.0-2")
        report, finding = self.detector_identity(wrong_owner, catalog)
        report["findings"].append(finding)
        self.assertEqual(build(wrong_owner, self.root, report, COMPONENT, self.policy(catalog))["entries"], [])

    def test_exact_decoding_requires_the_pinned_projection(self):
        catalog, payload, _, _ = self.subject(False)
        row = catalog["entries"][0]
        claim, = row[signed_key_range.FIELD]
        view = payload[claim["offset"]:claim["offset"] + claim["size"]].translate(TEXT_BYTES)
        start = view.index(b"Public")
        stop = start + len(b"Public")
        steps = ((start, stop, "hex"),)
        # Use valid encoded bytes to exercise an exact, contracting transform.
        data = payload.replace(b"Public", b"546167")
        projected = data[claim["offset"]:claim["offset"] + claim["size"]].translate(TEXT_BYTES)
        updated = dict(claim, sha256=digest_bytes(data[claim["offset"]:claim["offset"] + claim["size"]]),
                       projection_sha256=digest_bytes(projected),
                       candidate_sha256=digest_bytes(view[:start] + b"Tag" + view[stop:]))
        pin = dict(signed_key_range.pin_for(row), outer_sha256=digest_bytes(data), matches=((updated, steps),))
        file = self.root / "decoded"
        file.write_bytes(data)
        row = dict(row, file_sha256=pin["outer_sha256"], signed_key_range=[updated])
        with patch.dict(signed_key_range.PINS, {(ELF_PATH, None): pin}):
            self.assertEqual(signed_key_range.verify(file, b"", row), {updated["candidate_sha256"]: updated})
            file.write_bytes(data.replace(b"546167", b"546168"))
            self.assertEqual(signed_key_range.verify(file, b"", row), {})
