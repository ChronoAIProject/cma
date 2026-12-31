"""Stage-1 required Web and qualification contracts exercised at their entrypoints."""

from contextlib import redirect_stdout
from copy import deepcopy
from io import StringIO
from itertools import product
import json
import os
from pathlib import Path
import re
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from gate import evaluate
from test_gates import needs as gate_needs
import web_qualification
import web_result
from web_job_evidence import successful_attempts
from web_unit_reports import CRITICAL_SOURCES, LIVE_COMPAT_CASE, METRICS, REPORT_JOBS, WORK_STEPS

REVISION = "a" * 40
RUN_ID = 123
WORKFLOWS = Path(__file__).resolve().parents[2] / "workflows"
QUALIFICATION_LEGACY = {name: ["Run the full suite"] for name in web_qualification.LEGACY_JOBS}
QUALIFICATION_STEPS = {**web_qualification.MATRIX_STEPS, **QUALIFICATION_LEGACY}


def needs(jobs):
    return {name: {"result": "success", "outputs": {}} for name in jobs}


def execution(name, steps, attempt=1, conclusion="success"):
    return {
        "name": f"Web call / {name}", "run_id": RUN_ID, "run_attempt": attempt,
        "status": "completed", "conclusion": conclusion,
        "steps": [{"name": step, "conclusion": "success"} for step in steps],
    }


def workflow_shards():
    """The browser shards that the workflow files start, with their matrix lists filled in."""
    shards = []
    for name in ("ci-web-regressions.yml", "ci-web-polling.yml"):
        text = (WORKFLOWS / name).read_text()
        lists = {key: values.split(", ") for key, values in re.findall(r"^ +(\w+): \[(.+)\]$", text, re.M)}
        for shard in re.findall(r'^ +(?:- )?shard: "?([^"\n]+)"?$', text, re.M):
            if shard == "${{ matrix.shard }}":  # The rows of this matrix name their shards.
                continue
            keys = re.findall(r"\$\{\{ matrix\.(\w+) \}\}", shard)
            pattern = re.sub(r"\$\{\{ matrix\.\w+ \}\}", "{}", shard)
            shards += [pattern.format(*values) for values in product(*(lists[key] for key in keys))]
    return shards


class WebResultTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.temp = Path(directory.name)
        self.folder = self.temp / "web-unit-reports"
        self.folder.mkdir()
        self.root = self.temp / "checkout" / "web"
        self.required = needs(web_result.JOBS)
        self.jobs = [execution(name, steps) for name, steps in WORK_STEPS.items()]
        self.jobs.append(execution("Web lint and types", ("Lint", "Type check")))
        self.files = [self.root / f"file{i}.test.ts" for i in range(1, 5)]
        self.coverage = self.write_receipt("coverage", self.files[0])
        self.write(self.coverage / "coverage-selection.json", [self.files[0].name])
        self.discovery = self.coverage / "discovery.json"
        self.write_discovery(self.files)
        self.coverage_dir = self.coverage / "coverage"
        self.coverage_dir.mkdir()
        sources = {str(self.root / path): {} for path in CRITICAL_SOURCES}
        self.write(self.coverage_dir / "coverage-final.json", sources)
        self.metrics = {metric: {"total": 100, "covered": 80} for metric in METRICS}
        self.summary = {**sources, "total": self.metrics}
        self.write(self.coverage_dir / "coverage-summary.json", self.summary)
        for number, file in enumerate(self.files, 1):
            self.write_receipt(f"shard-{number}", file)

    def write(self, path, value):
        path.write_text(json.dumps(value), encoding="utf-8")

    def write_discovery(self, files):
        self.write(self.discovery, [{"file": str(file)} for file in files])

    def receipt(self, name, attempt=1):
        return self.folder / f"web-unit-report-{attempt}-{name}"

    def write_receipt(self, name, file, *, attempt=1, revision=REVISION, extra_case=None):
        folder = self.receipt(name, attempt)
        folder.mkdir(exist_ok=True)
        self.write(folder / "environment.json", {
            "root": str(self.root), "revision": revision, "responseCompatEnabled": False,
        })
        cases = [{"fullName": "works", "status": "passed"}]
        if extra_case is not None:
            cases.append(extra_case)
        self.write(folder / "tests.json", {
            "success": True, "numFailedTests": 0, "numTotalTests": len(cases), "numPassedTests": 1,
            "numPendingTests": int(extra_case is not None and extra_case["status"] == "skipped"),
            "numTodoTests": 0,
            "testResults": [{"name": str(file), "status": "passed", "assertionResults": cases}],
        })
        return folder

    def run_result(self, *, attempt=1, jobs=None, required=None):
        self.write(self.temp / "web-unit-jobs.json", [{"jobs": self.jobs if jobs is None else jobs}])
        payload = json.dumps(self.required if required is None else required)
        output = StringIO()
        with (patch.dict(os.environ, {"NEEDS": payload, "RUNNER_TEMP": str(self.temp),
                                      "GITHUB_RUN_ID": str(RUN_ID), "GITHUB_RUN_ATTEMPT": str(attempt),
                                      "GITHUB_SHA": REVISION}), redirect_stdout(output)):
            status = web_result.main()
        return status, output.getvalue()

    def rejects(self, pattern, **kwargs):
        status, output = self.run_result(**kwargs)
        self.assertEqual(status, 1)
        self.assertIn(pattern, output)

    def test_required_job_results_and_discovery(self):
        self.assertEqual(web_result.JOBS, ("web-units", "web-critical-coverage", "web-quality"))
        status, output = self.run_result()
        self.assertEqual(status, 0)
        self.assertIn("PASS required Web lint, typecheck, units and critical coverage: 4 discovered files", output)
        for name in self.required:
            for result in ("failure", "cancelled", "skipped", "timed_out", None):
                with self.subTest(job=name, outcome=result):
                    mutated = deepcopy(self.required)
                    if result is None:
                        del mutated[name]
                    else:
                        mutated[name]["result"] = result
                    self.rejects("Required Web tests incomplete", required=mutated)
        self.rejects("must need exactly", required={**self.required, "web-journeys": {"result": "success"}})

    def test_malformed_required_payload_cannot_claim_success(self):
        for payload in ([], "success", {"web-units": "success", "web-critical-coverage": {}}):
            with self.subTest(payload=payload):
                self.rejects("Required Web tests incomplete", required=payload)

    def test_every_required_job_and_execution_step_fails_closed(self):
        for index, original in enumerate(self.jobs):
            with self.subTest(job=original["name"], change="missing job"):
                self.rejects("Missing Web execution", jobs=self.jobs[:index] + self.jobs[index + 1:])
            for result in ("failure", "cancelled", "skipped", "timed_out"):
                with self.subTest(job=original["name"], change=result):
                    rerun = dict(original, conclusion=result, run_attempt=2)
                    self.rejects("did not succeed", attempt=2, jobs=[rerun, *self.jobs])
            for step in original["steps"]:
                others = [item for item in original["steps"] if item != step]
                changes = [[], [step, step]]
                changes.extend([dict(step, conclusion=result)]
                               for result in ("skipped", "failure", "cancelled", "timed_out"))
                for change in changes:
                    with self.subTest(job=original["name"], step=step["name"], entries=change):
                        rerun = dict(original, steps=[*others, *change], run_attempt=2)
                        self.rejects("Required work did not succeed", attempt=2, jobs=[rerun, *self.jobs])
            with self.subTest(job=original["name"], change="wrong run"):
                wrong_run = dict(original, run_id=RUN_ID + 1)
                self.rejects("Unexpected Web execution", jobs=[wrong_run, *self.jobs])
            with self.subTest(job=original["name"], change="duplicate attempt"):
                self.rejects("Unexpected Web execution", jobs=[original, *self.jobs])

    def test_latest_quality_attempt_can_recover_without_a_test_receipt(self):
        old = dict(self.jobs[-1], conclusion="failure")
        new = dict(old, conclusion="success", run_attempt=2)
        self.assertEqual(self.run_result(attempt=2, jobs=[old, new, *self.jobs[:-1]])[0], 0)

    def test_every_required_execution_needs_its_current_report_and_revision(self):
        for name, receipt in REPORT_JOBS.items():
            file = self.receipt(receipt) / "tests.json"
            with self.subTest(job=name, change="missing receipt"):
                original = file.read_bytes()
                try:
                    file.unlink()
                    self.rejects("Web execution evidence incomplete")
                    file.write_text("{", encoding="utf-8")
                    self.rejects("Web execution evidence incomplete")
                finally:
                    file.write_bytes(original)
            environment = file.with_name("environment.json")
            with self.subTest(job=name, change="wrong revision"):
                original = environment.read_bytes()
                try:
                    payload = json.loads(original)
                    self.write(environment, {**payload, "revision": "b" * 40})
                    self.rejects("does not identify this checkout")
                finally:
                    environment.write_bytes(original)
            with self.subTest(job=name, change="stale rerun"):
                rerun = execution(name, WORK_STEPS[name], attempt=2)
                self.rejects(f"web-unit-report-2-{receipt}", attempt=2, jobs=[rerun, *self.jobs])
        self.assertEqual(self.run_result(attempt=2)[0], 0)
        self.write_receipt("shard-4", self.files[3], attempt=2)
        jobs = [execution("Web units (4/4)", WORK_STEPS["Web units (4/4)"], attempt=2), *self.jobs]
        self.assertEqual(self.run_result(attempt=2, jobs=jobs)[0], 0)

    def test_discovery_rejects_overlap_and_omitted_files_in_each_shard(self):
        for index, file in enumerate(self.files):
            receipt = f"shard-{index + 1}"
            with self.subTest(shard=receipt, change="overlap"):
                self.write_receipt(receipt, self.files[(index + 1) % len(self.files)])
                self.rejects("repeats files")
            with self.subTest(shard=receipt, change="omitted discovered file"):
                self.write_receipt(receipt, self.root / "unexpected.test.ts")
                self.rejects("differ from Vitest discovery")
            self.write_receipt(receipt, file)
        self.write_discovery(self.files[:-1])
        self.rejects("differ from Vitest discovery")
        self.write_discovery(self.files + [self.root / "new.test.ts"])
        self.rejects("differ from Vitest discovery")

    def test_coverage_must_execute_its_complete_selected_file_set(self):
        self.write(self.coverage / "coverage-selection.json", [file.name for file in self.files[:2]])
        self.rejects("Critical coverage files differ")
        self.write_receipt("coverage", self.files[1])
        self.write(self.coverage / "coverage-selection.json", [self.files[0].name])
        self.rejects("Critical coverage files differ")

    def test_coverage_sources_and_each_threshold_are_required(self):
        summary = self.coverage_dir / "coverage-summary.json"
        for source in CRITICAL_SOURCES:
            with self.subTest(source=source):
                path = str(self.root / source)
                self.write(summary, {key: value for key, value in self.summary.items() if key != path})
                self.rejects("both designated sources")
        for metric in METRICS:
            with self.subTest(metric=metric):
                self.metrics[metric]["covered"] = 79
                self.write(summary, self.summary)
                self.rejects(f"{metric} threshold")
                self.metrics[metric]["covered"] = 80

    def test_only_the_known_live_compat_case_can_be_skipped_in_fixture_mode(self):
        file, title = LIVE_COMPAT_CASE
        case = {"fullName": title, "status": "skipped"}
        self.write_receipt("shard-4", self.files[3], extra_case=case)
        self.rejects("Unexpected unexecuted")
        self.files[3] = self.root / file
        self.write_discovery(self.files)
        folder = self.write_receipt("shard-4", self.files[3], extra_case=case)
        status, output = self.run_result()
        self.assertEqual(status, 0)
        self.assertIn("Fixture-mode exclusion", output)
        environment = folder / "environment.json"
        payload = json.loads(environment.read_text())
        self.write(environment, {**payload, "responseCompatEnabled": True})
        self.rejects("Unexpected unexecuted")
        self.write_receipt("shard-4", self.files[3], extra_case={**case, "fullName": "different case"})
        self.rejects("Unexpected unexecuted")
        self.write_receipt("shard-4", self.files[3], extra_case={**case, "status": "pending"})
        self.rejects("Unexpected unexecuted")

    def qualification(self, jobs, outcomes):
        self.write(self.temp / "web-qualification-jobs.json", [{"jobs": jobs}])
        self.write(self.temp / "web-qualification-steps.json", QUALIFICATION_LEGACY)
        summary = self.temp / "step-summary.md"
        output = StringIO()
        with (patch.dict(os.environ, {"NEEDS": json.dumps(outcomes), "RUNNER_TEMP": str(self.temp),
                                      "GITHUB_RUN_ID": str(RUN_ID), "GITHUB_RUN_ATTEMPT": "1",
                                      "GITHUB_STEP_SUMMARY": str(summary)}), redirect_stdout(output)):
            status = web_qualification.main()
        self.assertTrue(summary.read_text().endswith(output.getvalue()))
        return status, output.getvalue()

    def test_qualification_outcomes_do_not_modify_required_receipts_or_result(self):
        jobs = [execution(name, steps) for name, steps in QUALIFICATION_STEPS.items()]
        qualified = needs(web_qualification.JOBS)
        self.assertEqual(self.qualification(jobs, qualified)[0], 0)
        for result, expected in (("failure", "failed"), ("cancelled", "incomplete"),
                                 ("skipped", "incomplete"), (None, "incomplete")):
            with self.subTest(qualification=result):
                outcome = deepcopy(qualified)
                if result is None:
                    del outcome["web-journeys"]
                else:
                    outcome["web-journeys"]["result"] = result
                status, detail = self.qualification(jobs, outcome)
                self.assertEqual(status, 1)
                self.assertIn(f"Web qualification {expected}", detail)
                self.assertEqual(self.run_result(jobs=[*self.jobs, *jobs])[0], 0)
                self.assertEqual(evaluate("web", gate_needs("web"), split=True), "passed")

    def test_failed_qualification_names_failed_and_skipped_steps(self):
        name = "Web browser: lifecycle and recovery"
        legacy = {**QUALIFICATION_LEGACY, name: ["First suite", "Second suite", "Third suite"]}
        job = execution(name, legacy[name], conclusion="failure")
        job["steps"][0]["conclusion"] = "failure"
        job["steps"][2]["conclusion"] = "skipped"
        earlier = execution(name, legacy[name])
        latest = dict(job, run_attempt=2)
        outcomes = needs(web_qualification.JOBS)
        outcomes["web-lifecycle"]["result"] = "failure"
        status, detail = web_qualification.check(outcomes, [{"jobs": [latest, earlier]}], RUN_ID, 2, legacy)
        self.assertEqual(status, "failed")
        self.assertEqual(detail.splitlines(), ["Failed jobs: web-lifecycle",
                                               f"{name}, failed: First suite",
                                               f"{name}, did not run: Third suite"])

    def test_every_qualification_matrix_child_and_receipt_step_is_required_there(self):
        self.assertCountEqual(web_qualification.BROWSER_SHARDS, workflow_shards())
        jobs = [execution(name, steps) for name, steps in QUALIFICATION_STEPS.items()]
        selected = needs(web_qualification.JOBS)
        for index, job in enumerate(jobs):
            with self.subTest(execution=job["name"], change="missing"):
                status, _ = self.qualification(jobs[:index] + jobs[index + 1:], selected)
                self.assertEqual(status, 1)
            for step in job["steps"]:
                with self.subTest(execution=job["name"], step=step["name"]):
                    incomplete = dict(job, steps=[entry for entry in job["steps"] if entry != step])
                    status, _ = self.qualification([incomplete, *jobs[:index], *jobs[index + 1:]], selected)
                    self.assertEqual(status, 1)

    def test_promotion_example_requires_both_html_engines_and_the_matching_preview(self):
        promoted = {
            name: QUALIFICATION_STEPS[name] for name in ("Build Web preview (html)",
                                                         "Web browser (html-chromium)",
                                                         "Web browser (html-webkit)")
        }
        jobs = [execution(name, steps) for name, steps in promoted.items()]
        required_stage1 = [*self.jobs, *jobs]
        for index, job in enumerate(jobs):
            with self.subTest(execution=job["name"]):
                incomplete = [*self.jobs, *jobs[:index], *jobs[index + 1:]]
                self.assertEqual(self.run_result(jobs=incomplete)[0], 0)
                with self.assertRaisesRegex(ValueError, "Missing Web execution"):
                    successful_attempts([{"jobs": incomplete}], RUN_ID, 1, {**web_result.REQUIRED_STEPS, **promoted})
        self.assertEqual(len(successful_attempts([{"jobs": required_stage1}], RUN_ID, 1,
                                                 {**web_result.REQUIRED_STEPS, **promoted})), 9)
        failed = dict(jobs[1], conclusion="failure")
        stage1_jobs = [*self.jobs, jobs[0], failed, jobs[2]]
        self.assertEqual(self.run_result(jobs=stage1_jobs)[0], 0)
        with self.assertRaisesRegex(ValueError, "html-chromium.*did not succeed"):
            successful_attempts([{"jobs": stage1_jobs}], RUN_ID, 1, {**web_result.REQUIRED_STEPS, **promoted})


class OuterWebGateTests(unittest.TestCase):
    def test_both_callers_preserve_selection_and_the_image_exception(self):
        for split in (False, True):
            self.assertEqual(evaluate("web", gate_needs("web"), split=split), "passed")
            self.assertEqual(evaluate("web", gate_needs("web", False), split=split), "skipped-by-path")
            for invalid in ("failure", "cancelled", "missing output"):
                with self.subTest(split=split, selection=invalid), self.assertRaises(ValueError):
                    data = gate_needs("web", False)
                    if invalid == "missing output":
                        del data["changes"]["outputs"]["web"]
                    else:
                        data["changes"]["result"] = invalid
                    evaluate("web", data, split=split)
        data = gate_needs("web")
        data["changes"]["outputs"]["pr_image_candidate"] = "mongo-validation-only"
        data["web-images"]["result"] = "skipped"
        self.assertEqual(evaluate("web", data, split=True, image_skip_enabled=True), "passed")
        data["web"]["result"] = "skipped"
        with self.assertRaises(ValueError):
            evaluate("web", data, split=True, image_skip_enabled=True)
