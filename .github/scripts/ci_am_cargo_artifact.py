"""Read the latest compatible, sealed develop Cargo artifact on a CI mount miss."""
import json
from pathlib import Path
import re
import subprocess

import staging_cd_cargo_artifact as artifacts
from staging_cd_build_cargo_keys import identity


def develop_base(env, event):
    # api-cargo-cache.context already verified the consumer repository and event ref.
    if env.get("GITHUB_EVENT_NAME") == "pull_request":
        base = event["pull_request"]["base"]
        artifacts.require(base["ref"] == "develop", "base")
        sha = base["sha"]
    else:
        artifacts.require(env.get("GITHUB_EVENT_NAME") == "merge_group", "event")
        group = event["merge_group"]
        artifacts.require(group["base_ref"] == "refs/heads/develop", "base")
        sha = group["base_sha"]
    artifacts.require(re.fullmatch(r"[a-f0-9]{40}", sha), "base")
    return sha


def fetch_base(root, base):
    # A shallow PR checkout contains neither the protected base nor its
    # predecessors. Fetch only commits, anchored at the event's base SHA.
    subprocess.run(["git", "fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--filter=tree:0",
                    "--depth=64", "origin", base], cwd=root, check=True, timeout=15)


def download(root, destination, env):
    base = develop_base(env, json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text()))
    key = identity(root, "am")
    name = artifacts.artifact_name("am", key.family)
    api = f"repos/{artifacts.REPO}/actions"
    listing = artifacts.github(f"{api}/artifacts?name={name}&per_page={artifacts.LISTING}", timeout=10)
    rows = listing["artifacts"]
    artifacts.require(isinstance(rows, list), "listing")
    candidates = []
    for row in rows:
        try:
            origin = artifacts.validate_artifact(row, name)
        except artifacts.FAILURES:
            continue
        candidates.append((row, origin))
    artifacts.require(candidates, "no compatible AM artifact")
    fetch_base(root, base)
    candidates.sort(key=lambda pair: pair[0]["id"], reverse=True)
    for row, origin in candidates[:artifacts.CANDIDATES]:
        try:
            if not artifacts.on_develop(root, origin["head_sha"], base, 5):
                continue
            path = f"{api}/runs/{origin['id']}"
            run = artifacts.github(path, timeout=10)
            attempt = run["run_attempt"]
            artifacts.require(type(attempt) is int and attempt > 0, "attempt")
            jobs = artifacts.github(f"{path}/attempts/{attempt}/jobs?per_page=100", timeout=10)
            producer = artifacts.validate_producer(run, jobs, row, "am")
        except artifacts.FAILURES:
            continue

        # Stop after one large download, even if its digest or seal fails.
        destination.parent.mkdir(mode=0o700)
        archive = destination.parent / "cargo.zip"
        artifacts.github(f"{api}/artifacts/{row['id']}/zip", timeout=90, output=archive)
        artifacts.unpack(archive, row, destination, key.family)
        archive.unlink()
        return key, producer["producer_run"]
    raise artifacts.Refused("no eligible develop artifact")
