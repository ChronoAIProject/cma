"""Verify reports from the four native shards and the critical coverage job."""

import json
from pathlib import Path

SHARDS = (1, 2, 3, 4)
CRITICAL_SOURCES = {"src/auth/context.tsx", "src/agent/transport/projection.ts"}
METRICS = ("lines", "branches", "functions", "statements")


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
    cases = [case for result in results for case in result["assertionResults"]]
    if (report["success"] is not True or report["numFailedTests"] != 0
            or len(cases) != report["numTotalTests"] or not report["numPassedTests"]
            or any(result["status"] != "passed" for result in results)
            or any(case["status"] not in ("passed", "pending", "skipped", "todo") for case in cases)
            or any(not case["fullName"] for case in cases)):
        raise ValueError("Web test report is incomplete or contains failures")
    return inventory((result["name"] for result in results), root), root


def require_reports(folder, attempt, revision):
    prefix = f"web-unit-report-{attempt}-"
    covered_folder = folder / f"{prefix}coverage"
    covered_files, coverage_root = read_test_files(covered_folder, revision)
    expected_files = inventory(
        (item["file"] for item in read_json(covered_folder, "discovery.json")), coverage_root,
    )
    seen = set()
    for number in SHARDS:
        files, _ = read_test_files(folder / f"{prefix}shard-{number}", revision)
        if seen & files:
            raise ValueError(f"Web unit shard {number} repeats files from another shard")
        seen.update(files)
    if seen != expected_files or not covered_files <= seen:
        raise ValueError("Web unit shards differ from Vitest discovery or omit critical coverage suites")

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
    return len(seen)
