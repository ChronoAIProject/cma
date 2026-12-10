from collections import Counter
from copy import deepcopy
import json
from pathlib import Path
import sys
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from repo_secrets import (
    discover_shards, partition, validate_partition, select_jobs, validate_gate,
    SCANNER_JOBS, PROOF_JOB, event_selection,
)


def case(module):
    cls = type("Example", (unittest.TestCase,), {"__module__": module})
    return cls()


class ScannerPartitionTests(unittest.TestCase):
    def setUp(self):
        self.first = case("test_first")
        self.second = case("test_second")
        self.alias = case("tests.test_second")
        self.known = {"test_first", "test_second"}
        self.discovered = [self.second, self.first, self.alias, self.first]

    def test_preserves_order_aliases_and_id_multiplicity(self):
        left, right = partition(self.discovered, self.known)
        self.assertEqual(left, [self.first, self.first])
        self.assertEqual(right, [self.second, self.alias])
        ids = lambda tests: Counter(test.id() for test in tests)
        self.assertFalse(ids(left).keys() & ids(right).keys())
        self.assertEqual(ids(left + right), ids(self.discovered))

    def test_rejects_partition_that_drops_a_module(self):
        extra = case("test_third")
        discovered = [*self.discovered, extra]
        left, right = partition(discovered, self.known | {"test_third"})
        with self.assertRaisesRegex(ValueError, "cover the full test inventory"):
            validate_partition(discovered, ([test for test in left if test is not extra], right))

    def test_rejects_partition_that_drops_one_copy_of_an_id(self):
        left, right = partition(self.discovered, self.known)
        with self.assertRaisesRegex(ValueError, "cover the full test inventory"):
            validate_partition(self.discovered, (left[:1], right))

    def test_rejects_overlapping_ids_even_with_the_right_total_count(self):
        left, right = partition(self.discovered, self.known)
        with self.assertRaisesRegex(ValueError, "must be disjoint"):
            validate_partition(self.discovered, (left[:1], [*right, self.first]))

    def test_rejects_unknown_module(self):
        with self.assertRaisesRegex(ValueError, "unknown scanner test module"):
            partition([*self.discovered, case("test_other")], self.known)

    def test_rejects_missing_module(self):
        with self.assertRaisesRegex(ValueError, "did not cover every frozen test module"):
            partition(self.discovered, self.known | {"test_other"})

    def test_rejects_empty_shard(self):
        with self.assertRaisesRegex(ValueError, "every scanner shard must contain tests"):
            partition([self.first], {"test_first"})

    def test_rejects_discovery_error(self):
        with TemporaryDirectory() as temporary, patch.object(sys, "path", sys.path.copy()):
            bundle = Path(temporary)
            (bundle / "SOURCE-MANIFEST.json").write_text(
                '{"files": [{"path": "tests/test_broken.py"}]}'
            )
            (bundle / "tests").mkdir()
            (bundle / "tests/test_broken.py").write_text("invalid python syntax\n")
            with self.assertRaisesRegex(ValueError, "frozen scanner test discovery failed"):
                discover_shards(bundle)


from gate import evaluate
from test_gates import needs as track_needs


class RepoSelectionTests(unittest.TestCase):
    sha = "f" * 40

    def needs(self, paths):
        selected = select_jobs(paths)
        receipt = {"candidate_sha": self.sha}
        needs = {
            "structure": {"result": "success"},
            "secrets": {"result": "success", "outputs": {
                **receipt, **{key: str(value).lower() for key, value in selected.items()},
            }},
        }
        for job in SCANNER_JOBS | {PROOF_JOB}:
            runs = selected["scanner" if job in SCANNER_JOBS else "proofs"]
            needs[job] = {"result": "success", "outputs": receipt.copy()} if runs else {"result": "skipped"}
        return needs

    def test_rust_only_change_skips_optional_jobs_and_passes_repo_gate(self):
        paths = ["api/crates/layer4-runtime/src/supervisor_warmup_tests.rs"]
        self.assertEqual(select_jobs(paths), {"scanner": False, "proofs": False})
        validate_gate(self.needs(paths), self.sha)
        outer = track_needs("repo")
        del outer["version-label"]
        self.assertEqual(evaluate("repo", outer, split=True), "passed")

    def test_actual_pr_comparison_uses_the_candidate_tree(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)

            def git(*args):
                return subprocess.run(["git", *args], cwd=root, check=True,
                                      capture_output=True, text=True).stdout.strip()

            git("init", "-q")
            git("config", "user.email", "fixture@example.com")
            git("config", "user.name", "Fixture")
            git("commit", "--allow-empty", "-qm", "base")
            base = git("rev-parse", "HEAD")
            git("checkout", "-qb", "feature")
            rust = root / "api/crates/layer4-runtime/src/supervisor_warmup_tests.rs"
            rust.parent.mkdir(parents=True)
            rust.write_text("fn fixture() {}")
            git("add", ".")
            git("commit", "-qm", "Rust test")
            head = git("rev-parse", "HEAD")
            git("checkout", "--detach", base)
            git("merge", "--no-ff", "-qm", "candidate", head)
            candidate = git("rev-parse", "HEAD")
            repository = "example/project"
            event = {"number": 1, "repository": {"full_name": repository},
                     "pull_request": {
                         "base": {"sha": base, "ref": "develop", "repo": {"full_name": repository}},
                         "head": {"sha": head, "ref": "feature", "repo": {"full_name": repository}},
                     }}
            self.assertEqual(event_selection(root, event, "pull_request", repository, candidate),
                             {"scanner": False, "proofs": False})
            with self.assertRaises(ValueError):
                event_selection(root, event, "pull_request", repository, head)
            push = {"repository": {"full_name": repository}, "ref": "refs/heads/develop",
                    "before": base, "after": candidate, "deleted": False}
            self.assertEqual(event_selection(root, push, "push", repository, candidate),
                             {"scanner": False, "proofs": False})
            event["pull_request"]["head"]["sha"] = base
            self.assertEqual(event_selection(root, event, "pull_request", repository, candidate),
                             {"scanner": True, "proofs": True})

    def test_every_catalog_build_input_selects_proofs(self):
        scripts = Path(__file__).resolve().parents[1]
        for catalog in scripts.glob("image*package-evidence.json"):
            paths = {f".github/scripts/{catalog.name}"}
            for row in json.loads(catalog.read_bytes())["entries"]:
                paths.update(row.get("ownership", {}).get("build_inputs", {}))
            for path in paths:
                with self.subTest(path=path):
                    self.assertEqual(select_jobs([path]), {"scanner": False, "proofs": True})

    def test_scanner_and_policy_selection(self):
        self.assertEqual(select_jobs([".github/scripts/image-secret-scanner/tests/test_scanner.py"]),
                         {"scanner": True, "proofs": False})
        self.assertEqual(select_jobs([".github/scripts/image_scanner_policy.py"]),
                         {"scanner": False, "proofs": True})

    def test_gate_rejects_missing_failed_skipped_or_stale_selected_jobs(self):
        needs = self.needs([".github/scripts/image-secret-scanner/test.py",
                            "api/crates/layer4-runtime/Dockerfile"])
        validate_gate(needs, self.sha)
        for job in needs:
            for outcome in ("failure", "cancelled", "skipped", "missing"):
                with self.subTest(job=job, outcome=outcome), self.assertRaises(ValueError):
                    invalid = deepcopy(needs)
                    if outcome == "missing":
                        del invalid[job]
                    else:
                        invalid[job]["result"] = outcome
                    validate_gate(invalid, self.sha)
        for job in SCANNER_JOBS | {PROOF_JOB, "secrets"}:
            for receipt in ("", "a" * 40):
                with self.subTest(job=job, receipt=receipt), self.assertRaises(ValueError):
                    invalid = deepcopy(needs)
                    invalid[job]["outputs"]["candidate_sha"] = receipt
                    validate_gate(invalid, self.sha)

    def test_gate_rejects_failure_even_for_unselected_jobs(self):
        needs = self.needs([])
        for job in SCANNER_JOBS | {PROOF_JOB}:
            with self.subTest(job=job), self.assertRaises(ValueError):
                invalid = deepcopy(needs)
                invalid[job]["result"] = "failure"
                validate_gate(invalid, self.sha)


if __name__ == "__main__":
    unittest.main()
