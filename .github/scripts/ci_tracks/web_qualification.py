"""Report selected Web qualification independently of the required unit gate."""

import json
import os
from pathlib import Path
import sys

from web_job_evidence import successful_attempts
from web_unit_reports import read_json

JOBS = ("web", "web-journeys", "web-lifecycle", "web-design", "web-conversation",
        "web-screenshots", "web-preview", "web-regressions", "web-polling")
LEGACY_JOBS = ("Web checks", "Web browser: harness and journeys",
               "Web browser: lifecycle and recovery", "Web browser: design, shell and auth",
               "Web browser: conversation and usage")
BROWSERS = ("chromium", "firefox", "webkit")
PREVIEW_PROFILES = ("default", "html", "outbound", "opening", "recovery")
BROWSER_SHARDS = (
    "html-chromium", "html-webkit", "outbound", "deliverable-preview",
    "answer-deliverables", "lifecycle-deletion", "lifecycle-navigation", "lifecycle-status",
    "stop-latency", "recovery-manual", "recovery-automatic",
    *(f"{suite}-{browser}" for suite in ("opening", "polling") for browser in BROWSERS),
    *(f"performance-{browser}-{focus}"
      for browser in BROWSERS for focus in ("readiness", "composer", "other")),
)
MATRIX_STEPS = {
    "Screenshot regression (390px)": ("Compare fixture screenshots", "Upload screenshot renderer identity"),
    "Screenshot regression (1600px)": ("Compare fixture screenshots", "Upload screenshot renderer identity"),
    **{f"Build Web preview ({profile})": ("Build compiled preview", "Upload compiled preview") for profile in PREVIEW_PROFILES},
    **{f"Web browser ({shard})": ("Execute and verify browser shard",) for shard in BROWSER_SHARDS},
}



def unfinished_steps(pages, legacy_steps):
    """Name the work steps that failed or did not run in the latest execution of each job."""
    latest = {}
    for job in (job for page in pages for job in page["jobs"]):
        name = job["name"].rsplit(" / ", 1)[-1]
        if name in legacy_steps and job["run_attempt"] >= latest.get(name, job)["run_attempt"]:
            latest[name] = job
    lines = []
    for name, job in latest.items():
        steps = {step["name"]: step["conclusion"] for step in job.get("steps", [])}
        failed = [step for step in legacy_steps[name] if steps.get(step) == "failure"]
        missing = [step for step in legacy_steps[name] if steps.get(step) not in ("success", "failure")]
        lines += [f"{name}, {label}: {', '.join(found)}"
                  for label, found in (("failed", failed), ("did not run", missing)) if found]
    return lines


def check(needs, pages, run_id, attempt, legacy_steps):
    if not isinstance(needs, dict) or set(needs) != set(JOBS):
        return "incomplete", "qualification summary needs the complete registered job set"
    outcomes = {name: value.get("result") if isinstance(value, dict) else None
                for name, value in needs.items()}
    failed = [name for name in JOBS if outcomes[name] in ("failure", "timed_out")]
    incomplete = [name for name in JOBS if outcomes[name] not in ("success", "failure", "timed_out")]
    if failed:
        detail = "Failed jobs: " + ", ".join(failed)
        if incomplete:
            detail += ". Incomplete jobs: " + ", ".join(incomplete)
        return "failed", "\n".join([detail, *unfinished_steps(pages, legacy_steps)])
    if incomplete:
        return "incomplete", "Incomplete jobs: " + ", ".join(incomplete)
    if (not isinstance(legacy_steps, dict) or set(legacy_steps) != set(LEGACY_JOBS)
            or any(not isinstance(steps, list) or not steps for steps in legacy_steps.values())):
        return "incomplete", "qualification evidence is missing the static or legacy work-step inventory"
    try:
        successful_attempts(pages, run_id, attempt, {**MATRIX_STEPS, **legacy_steps})
    except (KeyError, ValueError, TypeError) as error:
        return "incomplete", str(error)
    return "passed", "All static, browser, preview and screenshot qualification work succeeded."


def main():
    try:
        needs = json.loads(os.environ["NEEDS"])
        folder = Path(os.environ["RUNNER_TEMP"])
        status, detail = check(needs, read_json(folder, "web-qualification-jobs.json"),
                               int(os.environ["GITHUB_RUN_ID"]), int(os.environ["GITHUB_RUN_ATTEMPT"]),
                               read_json(folder, "web-qualification-steps.json"))
    except (OSError, KeyError, ValueError, TypeError) as error:
        status, detail = "incomplete", str(error)
    text = f"Web qualification {status}. {detail}"
    print(text)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as stream:
            stream.write(text + "\n")
    return int(status != "passed")


if __name__ == "__main__":
    sys.exit(main())
