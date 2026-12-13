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

JOBS = ("web", "web-units", "web-critical-coverage", "web-journeys", "web-lifecycle", "web-design", "web-conversation", "web-screenshots", "web-preview", "web-regressions", "web-polling")
BROWSERS = ("chromium", "firefox", "webkit")
PREVIEW_PROFILES = ("default", "html", "outbound", "opening")
BROWSER_SHARDS = (
    "html-chromium", "html-webkit", "outbound", "deliverable-preview",
    "event-worker-profile", "profile-authoring", "answer-deliverables",
    *(f"{suite}-{browser}" for suite in ("opening", "polling") for browser in BROWSERS),
    *(f"performance-{browser}-{focus}"
      for browser in BROWSERS for focus in ("readiness", "composer", "other")),
)
MATRIX_JOBS = {
    "Screenshot regression (390px)": "Compare fixture screenshots",
    "Screenshot regression (1600px)": "Compare fixture screenshots",
    **{f"Build Web preview ({profile})": "Build compiled preview" for profile in PREVIEW_PROFILES},
    **{f"Web browser ({shard})": "Execute and verify browser shard" for shard in BROWSER_SHARDS},
}


def require_matrices(pages, run_id, current_attempt):
    """Require each matrix child, including a previously successful child on a partial rerun."""
    executions = {name: {} for name in MATRIX_JOBS}
    for page in pages:
        for job in page["jobs"]:
            name = job["name"].rsplit(" / ", 1)[-1]
            if name not in executions:
                continue
            matches = executions[name]
            attempt = job["run_attempt"]
            if (job["run_id"] != run_id or type(attempt) is not int
                    or not 1 <= attempt <= current_attempt or attempt in matches):
                raise ValueError(f"Unexpected execution for {name}")
            matches[attempt] = job
    for name, required_step in MATRIX_JOBS.items():
        matches = executions[name]
        if not matches:
            raise ValueError(f"Missing Web matrix job: {name}")
        latest = matches[max(matches)]
        if latest["status"] != "completed" or latest["conclusion"] != "success":
            raise ValueError(f"Latest execution of {name} did not succeed")
        steps = [step for step in latest.get("steps", []) if step["name"] == required_step]
        if len(steps) != 1 or steps[0]["conclusion"] != "success":
            raise ValueError(f"Required work did not succeed in {name}: {required_step}")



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
        pages = read_json(folder, "web-unit-jobs.json")
        run_id, attempt = int(os.environ["GITHUB_RUN_ID"]), int(os.environ["GITHUB_RUN_ATTEMPT"])
        require_matrices(pages, run_id, attempt)
        attempts = report_attempts(pages, run_id, attempt)
        files = require_reports(folder / "web-unit-reports", attempts, os.environ["GITHUB_SHA"])
    except (OSError, KeyError, ValueError, TypeError) as error:
        print(f"::error title=Web reports incomplete::{error}")
        return 1
    print(f"PASS web result: all {len(JOBS)} Web jobs succeeded with {files} discovered unit files")
    return 0


if __name__ == "__main__":
    sys.exit(main())
