"""Verify the required Web unit, coverage, lint, typecheck and component style executions."""

import json
import os
from pathlib import Path
import sys

from web_job_evidence import successful_attempts
from web_unit_reports import REPORT_JOBS, WORK_STEPS, read_json, require_reports

JOBS = ("web-units", "web-critical-coverage", "web-quality", "web-styles")
REQUIRED_STEPS = {
    **WORK_STEPS,
    "Web lint and types": ("Lint", "Type check"),
    "Web component styles": ("Measure shared component styles",),
}


def check(needs):
    """Return why the Web track is incomplete, or None when every job succeeded."""
    if not isinstance(needs, dict) or set(needs) != set(JOBS):
        return "Web result must need exactly " + ", ".join(JOBS)
    failed = [name for name in JOBS
              if not isinstance(needs[name], dict) or needs[name].get("result") != "success"]
    return "Web jobs did not succeed: " + ", ".join(failed) if failed else None


def main():
    try:
        needs = json.loads(os.environ["NEEDS"])
    except (KeyError, ValueError):
        needs = None
    error = check(needs)
    if error:
        print(f"::error title=Required Web tests incomplete::{error}")
        return 1
    try:
        folder = Path(os.environ["RUNNER_TEMP"])
        pages = read_json(folder, "web-unit-jobs.json")
        run_id, attempt = int(os.environ["GITHUB_RUN_ID"]), int(os.environ["GITHUB_RUN_ATTEMPT"])
        attempts = successful_attempts(pages, run_id, attempt, REQUIRED_STEPS)
        report_attempts = {receipt: attempts[name] for name, receipt in REPORT_JOBS.items()}
        files, excluded = require_reports(folder / "web-unit-reports", report_attempts, os.environ["GITHUB_SHA"])
    except (OSError, KeyError, ValueError, TypeError) as error:
        print(f"::error title=Web execution evidence incomplete::{error}")
        return 1
    if excluded:
        print("Fixture-mode exclusion: responses-output-compat.test.ts (live response compatibility)")
    print(f"PASS required Web lint, typecheck, component styles, units and critical coverage: {files} discovered files")
    return 0


if __name__ == "__main__":
    sys.exit(main())
