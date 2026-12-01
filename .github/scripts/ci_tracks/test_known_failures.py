import contextlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET

import known_failures as gate
from rust import command


BINARY = "cma::bin/cma"
TEST = "sandbox::tests::retained_home"
TEST_ID = f"{BINARY} {TEST}"
ENTRY = {
    "test_id": TEST_ID,
    "owner": "lifecycle",
    "reason": "Retained home fixture lacks image evidence.",
    "since_commit": "a" * 40,
    "tracking_issue": 1,
}
ASSERTION_FAILURE = "test failure with exit code 101"


def report(*cases):
    totals = {
        "tests": str(len(cases)),
        "failures": str(sum(tag == "failure" for _, tag, _ in cases)),
        "errors": str(sum(tag == "error" for _, tag, _ in cases)),
        "skipped": str(sum(tag == "skipped" for _, tag, _ in cases)),
    }
    root = ET.Element("testsuites", totals)
    suite = ET.SubElement(root, "testsuite", {"name": BINARY, **totals})
    for name, tag, failure_type in cases:
        case = ET.SubElement(suite, "testcase", name=name, classname=BINARY)
        if tag:
            ET.SubElement(case, tag, type=failure_type or "")
    return ET.ElementTree(root)


class KnownFailuresTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.junit = Path(directory.name) / "junit.xml"
        self.registry = Path(directory.name) / "known-failures.json"
        self.registry.write_text(json.dumps([ENTRY]))
        self.entries = gate.load_registry(self.registry)

    def apply(self, status, *cases):
        report(*cases).write(self.junit)
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            result = gate.evaluate(status, self.junit, self.entries)
        return result, output.getvalue()

    def test_known_assertion_failure_is_reported_and_permitted(self):
        status, output = self.apply(100, (TEST, "failure", ASSERTION_FAILURE))
        self.assertEqual(status, 0)
        self.assertIn(TEST_ID, output)
        self.assertIn("#1", output)

    def test_pass_and_pass_on_retry_require_entry_removal(self):
        for tag in (None, "flakyFailure", "flakyError"):
            with self.subTest(tag=tag):
                status, output = self.apply(0, (TEST, tag, None))
                self.assertNotEqual(status, 0)
                self.assertIn("remove from known-failures", output)

    def test_unlisted_failure_is_fatal_even_with_a_listed_failure(self):
        status, _ = self.apply(
            100, (TEST, "failure", ASSERTION_FAILURE),
            (TEST + "_other", "failure", ASSERTION_FAILURE),
        )
        self.assertEqual(status, 100)

    def test_other_shards_can_pass_without_a_listed_test(self):
        status, _ = self.apply(0, ("other::test", None, None))
        self.assertEqual(status, 0)

    def test_errors_crashes_and_skips_are_fatal_for_listed_tests(self):
        for tag, kind, exit_status in (
            ("error", "test timed out", 100),
            ("failure", "test aborted with signal SIGABRT", 100),
            ("skipped", None, 0),
        ):
            with self.subTest(tag=tag):
                status, _ = self.apply(exit_status, (TEST, tag, kind))
                self.assertNotEqual(status, 0)

    def test_report_must_account_for_the_exit_status(self):
        for status, cases in (
            (100, ((TEST, None, None),)),
            (0, ((TEST, "failure", ASSERTION_FAILURE),)),
        ):
            with self.subTest(status=status):
                with self.assertRaisesRegex(ValueError, "exit status disagrees"):
                    self.apply(status, *cases)

    def test_missing_or_inconsistent_results_remain_fatal(self):
        with self.assertRaises(OSError):
            gate.evaluate(100, self.junit, self.entries)
        tree = report((TEST, "failure", ASSERTION_FAILURE))
        tree.getroot().set("failures", "2")
        tree.write(self.junit)
        with self.assertRaises(ValueError):
            gate.evaluate(100, self.junit, self.entries)

    def test_runner_errors_keep_the_original_status(self):
        self.assertEqual(gate.evaluate(102, self.junit, self.entries), 102)

    def test_unit_runner_applies_policy_when_cma_is_selected(self):
        for packages in (["cma"], ["*"]):
            self.assertIn("--known-failures", command("tests", packages, 1))
        self.assertNotIn("--known-failures", command("tests", ["cmaeg"], 1))

    def test_shell_entrypoint_under_nounset_with_and_without_report(self):
        # /bin/bash is Bash 3.2 on macOS. The wrapper enables nounset itself.
        root = self.junit.parent
        (root / "api").mkdir()
        scripts = root / ".github" / "scripts"
        (scripts / "ci_tracks").mkdir(parents=True)
        wrapper = scripts / "backend-nextest.sh"
        shutil.copyfile(Path(__file__).resolve().parents[1] / wrapper.name, wrapper)
        (scripts / "ci_tracks" / "known_failures.py").write_text(
            "import json, sys\nprint(json.dumps(sys.argv[1:]))\n"
        )
        report_path = str(root / "existing report.xml")
        env = dict(os.environ, CI="false")
        for name in ("BASH_ENV", "CMA_NEXTEST_REUSE", "CMA_NEXTEST_KNOWN_FAILURE_REPORT"):
            env.pop(name, None)
        for report_args in ([], ["--report", report_path]):
            with self.subTest(report_args=report_args):
                run_env = dict(env)
                if report_args:
                    run_env["CMA_NEXTEST_KNOWN_FAILURE_REPORT"] = report_path
                result = subprocess.run(
                    ["/bin/bash", "-u", str(wrapper), "--known-failures", "run"],
                    env=run_env, capture_output=True, text=True, timeout=10,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(json.loads(result.stdout), [
                    "--profile", "default", *report_args, "--",
                    "cargo", "nextest", "run", "--workspace", "--locked", "--no-tests", "fail",
                ])

    def test_registry_requires_exact_unique_ids_and_metadata(self):
        for entries in (
            [ENTRY, ENTRY],
            [{**ENTRY, "test_id": "sandbox::*"}],
            [{**ENTRY, "tracking_issue": True}],
            [{**ENTRY, "since_commit": "develop"}],
        ):
            with self.subTest(entries=entries):
                self.registry.write_text(json.dumps(entries))
                with self.assertRaises(ValueError):
                    gate.load_registry(self.registry)


if __name__ == "__main__":
    unittest.main()
