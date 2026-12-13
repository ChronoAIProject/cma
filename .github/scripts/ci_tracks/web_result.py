"""Verify the five required Web unit and critical coverage executions."""

import json
import os
from pathlib import Path
import sys

from web_unit_reports import read_json, report_attempts, require_reports

JOBS = ("web-units", "web-critical-coverage")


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
        attempts = report_attempts(pages, run_id, attempt)
        files, excluded = require_reports(folder / "web-unit-reports", attempts, os.environ["GITHUB_SHA"])
    except (OSError, KeyError, ValueError, TypeError) as error:
        print(f"::error title=Web reports incomplete::{error}")
        return 1
    if excluded:
        print("Fixture-mode exclusion: responses-output-compat.test.ts (live response compatibility)")
    print(f"PASS required Web units and critical coverage: {files} discovered files")
    return 0


if __name__ == "__main__":
    sys.exit(main())
