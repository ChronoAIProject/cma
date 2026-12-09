from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import tempfile
import unittest

from known_failure_coverage import inventory, reconcile, verify


UNIT = "cma::bin/cma tests::unit"
REMOVED = "cma::bin/cma tests::removed"
MONGO = "cma::bin/cma tests::mongo"
SECOND_UNIT = "cma::bin/cma tests::second_unit"


class KnownFailureCoverageTests(unittest.TestCase):
    def test_removed_registry_entry_fails_even_if_all_shards_passed(self):
        with self.assertRaisesRegex(ValueError, "missing from compiled inventory.*tests::removed"):
            reconcile({UNIT, REMOVED}, {UNIT: False}, {"default": [UNIT]})

    def test_compiled_test_omitted_from_all_reports_is_fatal(self):
        with self.assertRaisesRegex(ValueError, "missing from execution evidence.*tests::removed"):
            reconcile({UNIT, REMOVED}, {UNIT: False, REMOVED: False}, {"default": [UNIT]})

    def test_registered_tests_may_run_on_different_shards(self):
        reconcile(
            {UNIT, REMOVED, MONGO},
            {UNIT: False, REMOVED: False, MONGO: True},
            {"default": [REMOVED, UNIT], "mongo-ordinary": [MONGO]},
        )

    def test_duplicate_execution_is_fatal(self):
        with self.assertRaisesRegex(ValueError, "multiple executions.*tests::unit"):
            reconcile({UNIT}, {UNIT: False}, {"default": [UNIT, UNIT]})

    def test_test_in_wrong_suite_cannot_supply_evidence(self):
        with self.assertRaisesRegex(ValueError, "wrong profile.*tests::mongo"):
            reconcile({MONGO}, {MONGO: True}, {"default": [MONGO], "mongo-ordinary": []})

    def test_tracks_only_require_evidence_for_suites_they_run(self):
        reconcile({UNIT, MONGO}, {UNIT: False, MONGO: True}, {"default": [UNIT]})


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name)
        self.identity = {"revision": "1" * 40, "track": "am", "registry": "2" * 64}
        self.archive = "3" * 64
        self.entries = {UNIT, SECOND_UNIT, MONGO}
        self.write("unit-1/inventory.json", compiled={UNIT: False, SECOND_UNIT: False, MONGO: True})
        for index, observed in enumerate(([UNIT], [], [SECOND_UNIT]), start=1):
            self.write(f"unit-{index}/unit.json", profile="default", shard=str(index), observed=observed)
        for index in range(1, 9):
            self.write(f"mongo-{index}/shard.json", profile="mongo-ordinary", shard=f"{index}/8")
        self.write("mongo-2/result-count-1-2.json", profile="mongo-ordinary", shard="2/8", observed=[MONGO])

    def write(self, relative, **data):
        path = self.path / f"known-failures-{self.identity['revision']}-am-{relative}"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({**self.identity, "archive": self.archive, **data}), encoding="utf-8")
        return path

    def verify(self, unit_enabled=True):
        with redirect_stdout(io.StringIO()):
            verify(self.path, self.identity, self.entries, unit_enabled, mongo_enabled=True)

    def test_shard_artifacts_allow_split_execution_and_empty_mongo_shards(self):
        self.verify()

    def test_compiled_inventory_keeps_ignored_status_for_registry_entries(self):
        listing = {"rust-suites": {
            "cma::bin/cma": {"testcases": {
                "tests::unit": {"ignored": False},
                "tests::mongo": {"ignored": True},
                "tests::unregistered": {"ignored": False},
            }},
        }}
        self.assertEqual(inventory(listing, {UNIT, REMOVED, MONGO}), {UNIT: False, MONGO: True})

    def test_compiled_inventory_rejects_invalid_ignored_status(self):
        listing = {"rust-suites": {"cma::bin/cma": {"testcases": {"tests::unit": {"ignored": "false"}}}}}
        with self.assertRaisesRegex(ValueError, "Invalid compiled inventory.*tests::unit"):
            inventory(listing, {UNIT})

    def test_missing_shard_artifact_names_the_shard(self):
        report = self.write("unit-2/unit.json", profile="default", shard="2", observed=[])
        report.unlink()
        report.parent.rmdir()
        with self.assertRaisesRegex(ValueError, "artifact set mismatch.*unit-2"):
            self.verify()

    def test_missing_junit_file_is_fatal(self):
        self.write("unit-2/unit.json", profile="default", shard="2", observed=[]).unlink()
        with self.assertRaisesRegex(OSError, "unit-2/unit.json"):
            self.verify()

    def test_missing_archive_identity_is_fatal(self):
        inventory = self.write(
            "unit-1/inventory.json",
            compiled={UNIT: False, SECOND_UNIT: False, MONGO: True},
        )
        data = json.loads(inventory.read_text(encoding="utf-8"))
        del data["archive"]
        inventory.write_text(json.dumps(data), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Invalid compiled known-failure inventory"):
            self.verify()

    def test_missing_mongo_marker_is_fatal_even_when_shard_runs_no_partitions(self):
        self.write("mongo-1/shard.json").unlink()
        with self.assertRaisesRegex(OSError, "mongo-1/shard.json"):
            self.verify()

    def test_removed_test_is_diagnosed_even_if_mongo_artifact_is_missing(self):
        marker = self.write("mongo-1/shard.json")
        marker.unlink()
        marker.parent.rmdir()
        self.entries.add(REMOVED)
        with self.assertRaisesRegex(ValueError, "missing from compiled inventory.*tests::removed"):
            self.verify()

    def test_complete_inventory_cannot_excuse_missing_mongo_artifact(self):
        marker = self.write("mongo-1/shard.json")
        marker.unlink()
        marker.parent.rmdir()
        with self.assertRaisesRegex(ValueError, "artifact set mismatch.*mongo-1"):
            self.verify()

    def test_stale_inventory_cannot_prove_a_test_was_removed(self):
        self.entries.add(REMOVED)
        self.write("unit-1/inventory.json", revision="4" * 40, compiled={})
        with self.assertRaisesRegex(ValueError, "evidence identity mismatch.*unit-1/inventory.json"):
            self.verify()

    def test_mismatched_execution_artifact_fails(self):
        for key, wrong in (
            ("revision", "4" * 40),
            ("track", "eg"),
            ("registry", "5" * 64),
            ("archive", "6" * 64),
            ("profile", "mongo-ordinary"),
            ("shard", "2"),
        ):
            with self.subTest(key=key):
                record = {"profile": "default", "shard": "1", "observed": [UNIT], key: wrong}
                self.write("unit-1/unit.json", **record)
                with self.assertRaisesRegex(ValueError, "evidence identity mismatch.*unit-1/unit.json"):
                    self.verify()

    def test_mongo_only_track_accepts_inventory_without_unit_execution_artifacts(self):
        for index in (2, 3):
            report = self.write(f"unit-{index}/unit.json")
            report.unlink()
            report.parent.rmdir()
        self.write("unit-1/unit.json").unlink()
        self.verify(unit_enabled=False)


if __name__ == "__main__":
    unittest.main()
