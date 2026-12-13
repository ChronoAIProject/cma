"""Verify reports from the four native shards and the critical coverage job."""

import json
from collections import Counter
from pathlib import Path

from web_job_evidence import successful_attempts

SHARDS = (1, 2, 3, 4)
CRITICAL_SOURCES = {"src/auth/context.tsx", "src/agent/transport/projection.ts"}
METRICS = ("lines", "branches", "functions", "statements")
REPORT_JOBS = {f"Web units ({number}/4)": f"shard-{number}" for number in SHARDS}
REPORT_JOBS["Web critical coverage"] = "coverage"
WORK_STEPS = {
    name: ("Measure critical Web coverage" if receipt == "coverage" else "Run complete Web unit shard",)
    for name, receipt in REPORT_JOBS.items()
}
LIVE_COMPAT_CASE = (
    "src/api-client/tests/responses-output-compat.test.ts",
    "decodes actual legacy output, disconnects, retrieves, and replays the same command",
)


def read_json(folder, name):
    return json.loads((folder / name).read_text(encoding="utf-8"))


def inventory(names, root):
    files = [Path(name).relative_to(root).as_posix() for name in names]
    if not files or len(set(files)) != len(files) or any(".." in Path(file).parts for file in files):
        raise ValueError("Expected a nonempty inventory of distinct Web files")
    return set(files)


def read_test_files(folder, revision):
    environment = read_json(folder, "environment.json")
    root = Path(environment["root"])
    if not root.is_absolute() or environment["revision"] != revision:
        raise ValueError("Web report does not identify this checkout")
    report = read_json(folder, "tests.json")
    results = report["testResults"]
    files = inventory((result["name"] for result in results), root)
    counts = Counter()
    excluded = 0
    for result in results:
        file = Path(result["name"]).relative_to(root).as_posix()
        for case in result["assertionResults"]:
            status, title = case["status"], case["fullName"]
            if not isinstance(title, str) or not title.strip():
                raise ValueError("Web test result is missing its case title")
            if status != "passed":
                if (status != "skipped" or (file, title) != LIVE_COMPAT_CASE
                        or environment.get("responseCompatEnabled") is not False):
                    raise ValueError(f"Unexpected unexecuted or failed Web case in {file}")
                excluded += 1
            counts[status] += 1
    if (report["success"] is not True or report["numFailedTests"] != 0
            or sum(counts.values()) != report["numTotalTests"] or not counts["passed"]
            or counts["passed"] != report["numPassedTests"]
            or excluded != report["numPendingTests"] or report["numTodoTests"] != 0
            or any(result["status"] != "passed" or not result["assertionResults"] for result in results)):
        raise ValueError("Web test report is incomplete or contains failures")
    return files, root, excluded


def report_attempts(pages, run_id, current_attempt):
    """Find the latest execution of each job, including jobs retained on a rerun."""
    attempts = successful_attempts(pages, run_id, current_attempt, WORK_STEPS)
    return {receipt: attempts[name] for name, receipt in REPORT_JOBS.items()}


def require_reports(folder, attempts, revision):
    covered_folder = folder / f"web-unit-report-{attempts['coverage']}-coverage"
    covered_files, coverage_root, excluded = read_test_files(covered_folder, revision)
    if excluded:
        raise ValueError("Critical coverage must execute every selected case")
    selected_coverage = read_json(covered_folder, "coverage-selection.json")
    if not isinstance(selected_coverage, list) or covered_files != inventory(
        (coverage_root / file for file in selected_coverage), coverage_root,
    ):
        raise ValueError("Critical coverage files differ from the declared selection")
    expected_files = inventory(
        (item["file"] for item in read_json(covered_folder, "discovery.json")), coverage_root,
    )
    seen = set()
    for number in SHARDS:
        shard = f"shard-{number}"
        files, _, shard_exclusions = read_test_files(
            folder / f"web-unit-report-{attempts[shard]}-{shard}", revision,
        )
        excluded += shard_exclusions
        if seen & files:
            raise ValueError(f"Web unit shard {number} repeats files from another shard")
        seen.update(files)
    if seen != expected_files or not covered_files <= seen:
        raise ValueError("Web unit shards differ from Vitest discovery or omit critical coverage suites")
    if excluded > 1:
        raise ValueError("Live response compatibility case was excluded more than once")

    summary = read_json(covered_folder / "coverage", "coverage-summary.json")
    coverage = read_json(covered_folder / "coverage", "coverage-final.json")
    if (inventory((name for name in summary if name != "total"), coverage_root) != CRITICAL_SOURCES
            or inventory(coverage, coverage_root) != CRITICAL_SOURCES):
        raise ValueError("Critical coverage reports must contain both designated sources")
    for metric in METRICS:
        totals = summary["total"][metric]
        if not (0 < totals["total"] and 0 <= totals["covered"] <= totals["total"]
                and totals["covered"] * 100 >= totals["total"] * 80):
            raise ValueError(f"Critical Web coverage failed the {metric} threshold")
    return len(seen), excluded
