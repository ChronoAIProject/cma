"""Require every named Web track job to succeed.

CI / Web sees only the reusable Web workflow's aggregate result, which cannot
tell a skipped, cancelled or removed job from a passing one. This job sees
each one by name.
"""

import json
import os
from pathlib import Path
import sys

from web_unit_reports import read_json, report_attempts, require_reports

JOBS = ("web", "web-units", "web-critical-coverage", "web-journeys", "web-lifecycle", "web-design", "web-conversation", "web-screenshots")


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
        print(f"::error title=Web track incomplete::{error}")
        return 1
    try:
        folder = Path(os.environ["RUNNER_TEMP"])
        attempts = report_attempts(read_json(folder, "web-unit-jobs.json"),
                                   int(os.environ["GITHUB_RUN_ID"]), int(os.environ["GITHUB_RUN_ATTEMPT"]))
        files = require_reports(folder / "web-unit-reports", attempts, os.environ["GITHUB_SHA"])
    except (OSError, KeyError, ValueError, TypeError) as error:
        print(f"::error title=Web reports incomplete::{error}")
        return 1
    print(f"PASS web result: all {len(JOBS)} Web jobs succeeded with {files} discovered unit files")
    return 0


if __name__ == "__main__":
    sys.exit(main())
