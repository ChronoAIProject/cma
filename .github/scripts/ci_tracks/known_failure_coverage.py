"""Reconcile known failures across the successful shards of a Rust track."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import subprocess
import sys

from known_failures import REGISTRY, evidence_identity, load_registry, write_evidence
from rust import packages


UNIT = "default"
MONGO = "mongo-ordinary"
UNIT_SHARDS = range(1, 4)
MONGO_SHARDS = range(1, 9)


def require_compiled(entries, compiled):
    missing = set(entries) - compiled.keys()
    if missing:
        raise ValueError("Registered tests missing from compiled inventory. "
                         f"Update known-failures: {', '.join(sorted(missing))}")


def reconcile(entries, compiled, observed):
    require_compiled(entries, compiled)
    for profile, test_ids in observed.items():
        expected = {test_id for test_id in entries if compiled[test_id] == (profile == MONGO)}
        counts = Counter(test_ids)
        wrong = counts.keys() - expected
        if wrong:
            raise ValueError(f"Registered tests ran under the wrong profile: {', '.join(sorted(wrong))}")
        duplicates = {test_id for test_id, count in counts.items() if count > 1}
        if duplicates:
            raise ValueError(f"Registered tests report multiple executions: {', '.join(sorted(duplicates))}")
        omitted = expected - counts.keys()
        if omitted:
            raise ValueError(f"Registered tests missing from execution evidence: {', '.join(sorted(omitted))}")


def inventory(listing, entries):
    suites = listing.get("rust-suites") if isinstance(listing, dict) else None
    if not isinstance(suites, dict):
        raise ValueError("Invalid nextest inventory. Expected rust-suites.")
    compiled = {}
    for binary, suite in suites.items():
        testcases = suite.get("testcases") if isinstance(suite, dict) else None
        if not isinstance(testcases, dict):
            raise ValueError(f"Invalid nextest testcases for {binary}")
        for name, case in testcases.items():
            test_id = f"{binary} {name}"
            if test_id in entries:
                if not isinstance(case, dict) or type(case.get("ignored")) is not bool:
                    raise ValueError(f"Invalid compiled inventory for {test_id}")
                compiled[test_id] = case["ignored"]
    return compiled


def read_evidence(path, identity):
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict) or any(data.get(key) != value for key, value in identity.items()):
        raise ValueError(f"Known-failure evidence identity mismatch in {path.parent.name}/{path.name}")
    return data


def collect(path, identity, profile, shard, entries):
    data = read_evidence(path, {**identity, "profile": profile, "shard": shard})
    test_ids = data.get("observed")
    if not isinstance(test_ids, list) or any(
        not isinstance(test_id, str) or test_id not in entries for test_id in test_ids
    ):
        raise ValueError(f"Invalid registered test IDs in {path.name}")
    return test_ids


def verify(directory, identity, entries, unit_enabled, mongo_enabled):
    prefix = f"known-failures-{identity['revision']}-{identity['track']}"
    unit_dirs = {index: directory / f"{prefix}-unit-{index}" for index in UNIT_SHARDS}
    mongo_dirs = {index: directory / f"{prefix}-mongo-{index}" for index in MONGO_SHARDS}
    expected_dirs = set(unit_dirs.values() if unit_enabled else [unit_dirs[1]])
    if mongo_enabled:
        expected_dirs.update(mongo_dirs.values())
    data = read_evidence(unit_dirs[1] / "inventory.json", identity)
    archive, compiled = data.get("archive"), data.get("compiled")
    if (not isinstance(archive, str) or not re.fullmatch(r"[0-9a-f]{64}", archive)
            or not isinstance(compiled, dict) or any(
                test_id not in entries or type(ignored) is not bool
                for test_id, ignored in compiled.items()
            )):
        raise ValueError("Invalid compiled known-failure inventory")
    # A removed test can be diagnosed even if another shard failed to finish.
    require_compiled(entries, compiled)
    actual_dirs = set(directory.iterdir())
    if actual_dirs != expected_dirs:
        missing = ", ".join(sorted(path.name for path in expected_dirs - actual_dirs))
        unexpected = ", ".join(sorted(path.name for path in actual_dirs - expected_dirs))
        raise ValueError(f"Known-failure artifact set mismatch. Missing: {missing or 'none'}. "
                         f"Unexpected: {unexpected or 'none'}.")
    identity = {**identity, "archive": archive}
    observed = {}
    if unit_enabled:
        observed[UNIT] = [
            test_id for index, path in unit_dirs.items()
            for test_id in collect(path / "unit.json", identity, UNIT, str(index), entries)
        ]
    if mongo_enabled:
        observed[MONGO] = []
        for index, path in mongo_dirs.items():
            shard = f"{index}/8"
            # A successful shard can receive zero partitions. Its marker still
            # proves that the job completed against this archive and registry.
            read_evidence(path / "shard.json", {**identity, "profile": MONGO, "shard": shard})
            for report in sorted(path.glob("result-count-*.json")):
                observed[MONGO].extend(collect(report, identity, MONGO, shard, entries))
    reconcile(entries, compiled, observed)
    print(f"Known-failure coverage verified across {len(expected_dirs)} artifacts")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("inventory", "mongo-shard", "verify"))
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    try:
        if args.action == "inventory":
            write_evidence(args.path, compiled=inventory(json.load(sys.stdin), load_registry(REGISTRY)))
        elif args.action == "mongo-shard":
            write_evidence(args.path, profile=MONGO, shard=os.environ["MONGO_SHARD"])
        else:
            names = packages(os.environ["TRACK_PACKAGES"])
            verify(args.path, evidence_identity(), load_registry(REGISTRY),
                   unit_enabled=names == ["*"] or "cma" in names, mongo_enabled=os.environ["TRACK"] == "am")
    except (OSError, KeyError, ValueError, TypeError, subprocess.CalledProcessError) as error:
        print(f"Known-failure coverage failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
