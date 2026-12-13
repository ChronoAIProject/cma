"""The Web result job fails unless each named Web job succeeded."""

from contextlib import redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import web_result
from web_unit_reports import CRITICAL_SOURCES, METRICS, REPORT_JOBS


def needs(**overrides):
    value = {name: {"result": "success", "outputs": {}} for name in web_result.JOBS}
    for name, result in overrides.items():
        name = name.replace("_", "-")
        if result is None:
            value.pop(name)
        else:
            value[name] = {"result": result, "outputs": {}}
    return value


class WebResultTests(unittest.TestCase):
    def test_all_job_successes_pass(self):
        self.assertIsNone(web_result.check(needs()))

    def test_every_required_child_must_succeed(self):
        for job in web_result.JOBS:
            for result in ("skipped", "cancelled", "failure", "timed_out", "", "SUCCESS"):
                with self.subTest(job=job, result=result):
                    self.assertIn(job, web_result.check(needs(**{job: result})))
            with self.subTest(job=job, result="missing"):
                self.assertIsNotNone(web_result.check(needs(**{job: None})))

    def test_extra_or_malformed_needs_fail(self):
        self.assertIsNotNone(web_result.check(dict(needs(), extra={"result": "success"})))
        for value in (None, [], "success", {"web": "success"}):
            with self.subTest(value=value):
                self.assertIsNotNone(web_result.check(value))

    def test_web_matrices_fail_closed_on_missing_or_incomplete_work(self):
        jobs = [
            {"name": f"Web checks / {name}", "run_id": 123, "run_attempt": 1,
             "status": "completed", "conclusion": "success",
             "steps": [{"name": step, "conclusion": "success"}]}
            for name, step in web_result.MATRIX_JOBS.items()
        ]
        web_result.require_matrices([{"jobs": jobs}], 123, 1)
        for index, job in enumerate(jobs):
            with self.subTest(job=job["name"], result="missing"):
                remaining = jobs[:index] + jobs[index + 1:]
                with self.assertRaisesRegex(ValueError, "Missing Web matrix job"):
                    web_result.require_matrices([{"jobs": remaining}], 123, 1)
            for outcome in ("failure", "timed_out", "cancelled", "skipped", None):
                with self.subTest(job=job["name"], result=outcome):
                    rerun = dict(job, run_attempt=2, conclusion=outcome)
                    with self.assertRaisesRegex(ValueError, "did not succeed"):
                        web_result.require_matrices([{"jobs": [rerun]}, {"jobs": jobs}], 123, 2)
            step = job["steps"][0]
            for steps in ([], [dict(step, conclusion="skipped")], [step, step]):
                with self.subTest(job=job["name"], steps=steps):
                    rerun = dict(job, run_attempt=2, steps=steps)
                    with self.assertRaisesRegex(ValueError, "Required work did not succeed"):
                        web_result.require_matrices([{"jobs": [rerun]}, {"jobs": jobs}], 123, 2)
        web_result.require_matrices([{"jobs": jobs}], 123, 2)

    def test_entrypoint_exit_codes_and_diagnostics(self):
        cases = (
            ("success", json.dumps(needs()), 0, f"PASS web result: all {len(web_result.JOBS)} Web jobs succeeded"),
            ("missing job", json.dumps(needs(web=None)), 1, "Web result must need exactly"),
            ("invalid JSON", "not json", 1, "Web result must need exactly"),
            ("failed job", json.dumps(needs(web="failure")), 1, "Web jobs did not succeed: web"),
        )
        for case, payload, exit_code, message in cases:
            with self.subTest(case=case):
                output = StringIO()
                with (patch.dict(os.environ, {"NEEDS": payload, "RUNNER_TEMP": "/reports",
                                              "GITHUB_RUN_ID": "123", "GITHUB_RUN_ATTEMPT": "1",
                                              "GITHUB_SHA": "revision"}),
                      patch.object(web_result, "read_json"), patch.object(web_result, "require_matrices"),
                      patch.object(web_result, "report_attempts"),
                      patch.object(web_result, "require_reports", return_value=4), redirect_stdout(output)):
                    self.assertEqual(web_result.main(), exit_code)
                diagnostic = output.getvalue()
                self.assertIn(message, diagnostic)
                self.assertEqual(
                    diagnostic.startswith("::error title=Web track incomplete::"),
                    exit_code == 1,
                )


class WebReportTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.temp = Path(directory.name)
        self.folder = self.temp / "web-unit-reports"
        self.folder.mkdir()
        self.jobs = [self.job(name) for name in (*REPORT_JOBS, *web_result.MATRIX_JOBS)]
        self.root = self.folder / "workspace" / "web"
        self.files = [self.root / f"file{i}.test.ts" for i in range(1, 5)]
        self.coverage_folder = self.receipt("coverage", self.files[0])
        self.write(self.coverage_folder / "discovery.json", [{"file": str(file)} for file in self.files])
        self.coverage_directory = self.coverage_folder / "coverage"
        self.coverage_directory.mkdir()
        self.summary = {str(self.root / path): {} for path in CRITICAL_SOURCES}
        self.write(self.coverage_directory / "coverage-final.json", self.summary)
        self.summary["total"] = {metric: {"total": 100, "covered": 80} for metric in METRICS}
        self.write(self.coverage_directory / "coverage-summary.json", self.summary)
        for number, file in enumerate(self.files, 1):
            self.receipt(f"shard-{number}", file)

    def write(self, path, value):
        path.write_text(json.dumps(value), encoding="utf-8")

    def job(self, name, attempt=1, conclusion="success"):
        step = web_result.MATRIX_JOBS.get(name)
        return {"name": f"Web checks / {name}", "run_id": 123, "run_attempt": attempt,
                "status": "completed", "conclusion": conclusion,
                "steps": [{"name": step, "conclusion": conclusion}] if step else []}

    def receipt(self, name, file, attempt=1):
        folder = self.folder / f"web-unit-report-{attempt}-{name}"
        folder.mkdir(exist_ok=True)
        self.write(folder / "environment.json", {"root": str(self.root), "revision": "revision"})
        self.write(folder / "tests.json", {
            "success": True, "numFailedTests": 0, "numTotalTests": 1, "numPassedTests": 1,
            "testResults": [{"name": str(file), "status": "passed",
                             "assertionResults": [{"fullName": "works", "status": "passed"}]}],
        })
        return folder

    def check(self, attempt=1):
        attempts = web_result.report_attempts([{"jobs": self.jobs}], 123, attempt)
        return web_result.require_reports(self.folder, attempts, "revision")

    def test_disjoint_discovery_and_coverage_pass(self):
        self.assertEqual(self.check(), 4)

    def test_missing_shard_fails_even_when_matrix_reports_success(self):
        (self.folder / "web-unit-report-1-shard-4" / "tests.json").unlink()
        output = StringIO()
        self.write(self.temp / "web-unit-jobs.json", [{"jobs": self.jobs}])
        with (patch.dict(os.environ, {"NEEDS": json.dumps(needs()), "RUNNER_TEMP": str(self.temp),
                                      "GITHUB_RUN_ID": "123", "GITHUB_RUN_ATTEMPT": "1",
                                      "GITHUB_SHA": "revision"}),
              redirect_stdout(output)):
            self.assertEqual(web_result.main(), 1)
        self.assertIn("Web reports incomplete", output.getvalue())

    def test_browser_only_rerun_retains_successful_unit_reports(self):
        self.jobs.append(self.job("Web browser: harness and journeys", attempt=2))
        self.assertEqual(self.check(attempt=2), 4)

    def test_single_shard_rerun_requires_its_new_report(self):
        self.jobs.insert(0, self.job("Web units (4/4)", attempt=2))
        with self.assertRaisesRegex(FileNotFoundError, "web-unit-report-2-shard-4"):
            self.check(attempt=2)
        self.receipt("shard-4", self.files[3], attempt=2)
        self.assertEqual(self.check(attempt=2), 4)

    def test_latest_failed_cancelled_or_skipped_shard_rejects_older_success(self):
        for conclusion in ("failure", "cancelled", "skipped"):
            with self.subTest(conclusion=conclusion):
                rerun = self.job("Web units (4/4)", attempt=2, conclusion=conclusion)
                self.jobs.append(rerun)
                with self.assertRaisesRegex(ValueError, r"Web units \(4/4\) did not succeed"):
                    self.check(attempt=2)
                self.jobs.remove(rerun)

    def test_missing_job_is_rejected_even_with_a_report(self):
        self.jobs.remove(self.job("Web critical coverage"))
        with self.assertRaisesRegex(ValueError, "Web critical coverage did not succeed"):
            self.check()

    def test_overlapping_or_incomplete_shards_fail(self):
        self.receipt("shard-4", self.files[0])
        with self.assertRaisesRegex(ValueError, "repeats files"):
            self.check()
        self.receipt("shard-4", self.root / "unexpected.test.ts")
        with self.assertRaisesRegex(ValueError, "differ from Vitest discovery"):
            self.check()

    def test_missing_coverage_source_or_failed_threshold_fails(self):
        path = self.coverage_directory / "coverage-summary.json"
        source = next(str(self.root / file) for file in CRITICAL_SOURCES)
        original = self.summary.pop(source)
        self.write(path, self.summary)
        with self.assertRaisesRegex(ValueError, "both designated sources"):
            self.check()
        self.summary[source] = original
        self.summary["total"]["branches"]["covered"] = 79
        self.write(path, self.summary)
        with self.assertRaisesRegex(ValueError, "branches threshold"):
            self.check()


if __name__ == "__main__":
    unittest.main()
