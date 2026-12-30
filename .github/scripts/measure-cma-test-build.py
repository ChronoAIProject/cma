"""Measure one Cargo profile on a clean hosted Linux runner."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time


def sample_group(group):
    total = 0
    output = subprocess.check_output(["ps", "-eo", "pgid=,rss="], text=True)
    for line in output.splitlines():
        pgid, rss = map(int, line.split())
        if pgid == group:
            total += rss
    return total * 1024


def target_size(target):
    if not target.is_dir():
        return 0
    return int(subprocess.check_output(["du", "-sb", target], text=True).split()[0])


def measure(label, source, results, target, command, env):
    usage = results / f"{label}.time"
    peak_group = 0
    started = time.monotonic()
    with (results / f"{label}.log").open("w") as log:
        with subprocess.Popen(
            ["/usr/bin/time", "-v", "-o", usage, *command], cwd=source,
            env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
        ) as build:
            while build.poll() is None:
                peak_group = max(peak_group, sample_group(build.pid))
                time.sleep(1)
    report = usage.read_text() if usage.is_file() else ""
    rss = re.search(r"Maximum resident set size \(kbytes\): (\d+)", report)
    return {
        "exit": build.returncode,
        "wall_seconds": round(time.monotonic() - started, 3),
        "max_process_rss_bytes": int(rss[1]) * 1024 if rss else None,
        "max_sampled_group_rss_sum_bytes": peak_group,
        "target_bytes": target_size(target),
    }


def main():
    source, results = map(Path, sys.argv[1:])
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip()
    if commit != os.environ["MEASUREMENT_SOURCE"]:
        raise SystemExit("Unexpected measurement source")
    target = results.parent / "measurement-target"
    if target.exists():
        raise SystemExit("Use a cold target for each profile")
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), RUSTC_WRAPPER="", RUSTC_WORKSPACE_WRAPPER="")
    command = ["cargo", "nextest", "run", "--locked", "-p", "cma", "--bin", "cma", "--no-run"]
    edited = source / "crates/cma/src/config/guild_runtime.rs"
    original = edited.read_bytes()
    line = b'"CHRONO_GUILD_CLIENT_ID" => Some("synthetic-client"),'
    if original.count(line) != 1:
        raise SystemExit("Expected one matching test input")
    subprocess.run(["cargo", "fetch", "--locked"], cwd=source, env=env, check=True)

    result = {
        "commit": commit,
        "command": command,
        "profile": {key: env[key] for key in (
            "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG", "CARGO_INCREMENTAL", "CARGO_BUILD_JOBS",
        )},
        "runner_cpus": os.cpu_count(),
        "memory_note": "Sampled process-group RSS sums can count shared pages more than once.",
        "cold": measure("cold", source, results, target, command, env),
    }
    if result["cold"]["exit"] == 0:
        try:
            edited.write_bytes(original.replace(line, line.replace(b"synthetic-client", b"synthetic-client-edit")))
            result["one_file"] = measure("one-file", source, results, target, command, env)
        finally:
            edited.write_bytes(original)
    rendered = json.dumps(result, indent=2)
    (results / "result.json").write_text(rendered + "\n")
    print(rendered, flush=True)
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a") as summary:
        summary.write(f"### CMA test build profile measurement\n\n```json\n{rendered}\n```\n")
    return int(any(result[phase]["exit"] for phase in ("cold", "one_file") if phase in result))


if __name__ == "__main__":
    sys.exit(main())
