"""Run one partition of the frozen scanner suite and validate Repo job results."""

import argparse
from collections import Counter
from fnmatch import fnmatchcase
import json
import os
from pathlib import Path
import re
import sys
import subprocess
import unittest

from ci_events import VERIFICATION_EVENTS, full_ci_required
from git_comparison import check_sha, comparison_details, git


BUNDLE = Path(__file__).resolve().parents[1] / "image-secret-scanner"
SHARDS = (0, 1)
SCANNER_JOBS = {f"scanner-tests-{shard}" for shard in SHARDS}
PROOF_JOB = "runtime-package-proofs"


def select_jobs(paths):
    scanner = any(path.startswith(".github/scripts/image-secret-scanner/") for path in paths)
    # These two Omarchy assets live under src/, but are pinned image build inputs.
    proofs = any(
        path in {
            "api/crates/layer4-runtime/Dockerfile",
            "api/crates/layer4-runtime/src/omarchy/install.sh",
            "api/crates/layer4-runtime/src/omarchy/remove-google-account.patch",
            ".github/scripts/image-package-evidence.json",
            ".github/scripts/image_scanner_policy.py",
        }
        or path.startswith("api/crates/layer4-runtime/image/")
        or fnmatchcase(path, ".github/scripts/image-*-package-evidence.json")
        for path in paths
    )
    return {"scanner": scanner, "proofs": proofs}


def event_selection(root, event, name, repository, sha):
    if git(root, "rev-parse", "HEAD").decode().strip() != check_sha(sha):
        raise ValueError("repository checkout differs from candidate SHA")
    full_ci_required(event, name, repository)
    if name in VERIFICATION_EVENTS:
        return {"scanner": True, "proofs": True}
    if name == "push":
        if check_sha(event["after"]) != sha:
            raise ValueError("push checkout differs from candidate SHA")
        before = check_sha(event["before"])
        if before == "0" * 40:
            return {"scanner": True, "proofs": True}
        comparisons = [(before, sha)]
    elif name == "pull_request":
        base, head, uncertainty = comparison_details(root, event, name)
        if uncertainty:
            return {"scanner": True, "proofs": True}
        pull = event["pull_request"]
        parents = git(root, "rev-list", "--parents", "-n", "1", sha).decode().split()
        if parents != [sha, pull["base"]["sha"], pull["head"]["sha"]]:
            return {"scanner": True, "proofs": True}
        comparisons = [(base, head), (pull["base"]["sha"], sha)]
    else:
        base, head, uncertainty = comparison_details(root, event, name)
        if head != sha:
            raise ValueError("merge group checkout differs from candidate SHA")
        if uncertainty:
            return {"scanner": True, "proofs": True}
        comparisons = [(base, head)]
    paths = set()
    for before, after in comparisons:
        paths.update(git(root, "diff", "--name-only", "-z", "--no-renames", before, after, "--")
                     .decode("utf-8").split("\0"))
    return select_jobs(paths)


def iter_cases(suite):
    for test in suite:
        if isinstance(test, unittest.TestSuite):
            yield from iter_cases(test)
        else:
            yield test


def partition(discovered, known_modules):
    indices = {module: index % len(SHARDS) for index, module in enumerate(sorted(known_modules))}
    shards = tuple([] for _ in SHARDS)
    seen = set()
    for test in discovered:
        # Discovery loads test_scanner under two names. Keep both copies,
        # including the live Docker fixture, on the same shard.
        module = type(test).__module__.removeprefix("tests.")
        if module not in indices:
            raise ValueError(f"unknown scanner test module: {module}")
        seen.add(module)
        shards[indices[module]].append(test)
    if seen != known_modules:
        raise ValueError("scanner discovery did not cover every frozen test module")
    validate_partition(discovered, shards)
    return shards


def validate_partition(discovered, shards):
    if len(shards) != len(SHARDS) or any(not shard for shard in shards):
        raise ValueError("every scanner shard must contain tests")
    expected = Counter(test.id() for test in discovered)
    actual = Counter()
    for shard in shards:
        counts = Counter(test.id() for test in shard)
        if actual.keys() & counts.keys():
            raise ValueError("scanner shards must be disjoint")
        actual.update(counts)
    if actual != expected:
        raise ValueError("scanner shards must cover the full test inventory")


def discover_shards(bundle):
    manifest = json.loads((bundle / "SOURCE-MANIFEST.json").read_text())
    known_modules = {
        Path(entry["path"]).stem
        for entry in manifest["files"]
        if re.fullmatch(r"tests/test_\w+\.py", entry["path"])
    }
    sys.path.insert(0, str(bundle))
    loader = unittest.TestLoader()
    discovered = list(iter_cases(loader.discover(str(bundle / "tests"))))
    if loader.errors:
        raise ValueError("frozen scanner test discovery failed")
    return partition(discovered, known_modules)


def validate_gate(needs, sha):
    required = {"structure", "secrets"} | SCANNER_JOBS | {PROOF_JOB}
    if set(needs) != required or any(
        needs[job].get("result") != "success" for job in ("structure", "secrets")
    ):
        raise ValueError("repository structure and secret policy must succeed")
    check_sha(sha)
    selection = needs["secrets"].get("outputs", {})
    if (set(selection) != {"candidate_sha", "scanner", "proofs"}
            or selection["candidate_sha"] != sha
            or any(selection[key] not in {"true", "false"} for key in ("scanner", "proofs"))):
        raise ValueError("invalid candidate-bound repository selection")
    for job in SCANNER_JOBS | {PROOF_JOB}:
        selected = selection["scanner" if job in SCANNER_JOBS else "proofs"] == "true"
        expected = "success" if selected else "skipped"
        if needs[job].get("result") != expected:
            raise ValueError(f"{job} must report {expected}")
        if selected and needs[job].get("outputs") != {"candidate_sha": sha}:
            raise ValueError(f"{job} must report the candidate SHA")


def main():
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--shard", type=int, choices=SHARDS)
    mode.add_argument("--check-gate", action="store_true")
    mode.add_argument("--select", action="store_true")
    args = parser.parse_args()
    try:
        if args.select:
            sha = os.environ["GITHUB_SHA"]
            selection = event_selection(
                BUNDLE.parents[2], json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text()),
                os.environ["GITHUB_EVENT_NAME"], os.environ["GITHUB_REPOSITORY"], sha,
            )
            with open(os.environ["GITHUB_OUTPUT"], "a") as output:
                for key, value in selection.items():
                    output.write(f"{key}={str(value).lower()}\n")
                output.write(f"candidate_sha={sha}\n")
            return 0
        if args.check_gate:
            validate_gate(json.loads(os.environ["NEEDS"]), os.environ["GITHUB_SHA"])
            return 0
        shard = discover_shards(BUNDLE)[args.shard]
        result = unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(shard))
        return 0 if result.wasSuccessful() and result.testsRun == len(shard) else 1
    except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError) as error:
        print(f"Repository scanner checks failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
