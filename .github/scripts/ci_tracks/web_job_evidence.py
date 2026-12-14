"""Validate named work using the latest execution within the current Actions run."""


def successful_attempts(pages, run_id, current_attempt, expected):
    """Return the attempt for each execution with all declared work steps successful."""
    executions = {name: {} for name in expected}
    for page in pages:
        for job in page["jobs"]:
            name = job["name"].rsplit(" / ", 1)[-1]
            if name not in executions:
                continue
            matches = executions[name]
            attempt = job["run_attempt"]
            if (job["run_id"] != run_id or type(attempt) is not int
                    or not 1 <= attempt <= current_attempt or attempt in matches):
                raise ValueError(f"Unexpected Web execution for {name}")
            matches[attempt] = job
    attempts = {}
    for name, required_steps in expected.items():
        matches = executions[name]
        if not matches:
            raise ValueError(f"Missing Web execution: {name}")
        attempt = max(matches)
        latest = matches[attempt]
        if latest["status"] != "completed" or latest["conclusion"] != "success":
            raise ValueError(f"Latest execution of {name} did not succeed")
        for required_step in required_steps:
            steps = [step for step in latest.get("steps", []) if step["name"] == required_step]
            if len(steps) != 1 or steps[0]["conclusion"] != "success":
                raise ValueError(f"Required work did not succeed in {name}: {required_step}")
        attempts[name] = attempt
    return attempts
