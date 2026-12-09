"""Apply the tracked known-failure policy to completed nextest runs."""

import argparse
from collections import Counter
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET


REGISTRY = Path(__file__).with_name("known-failures.json")
ROOT = Path(__file__).resolve().parents[3]
TEST_ID = re.compile(r"[a-zA-Z0-9_.:/-]+ [a-zA-Z0-9_]+(?:::[a-zA-Z0-9_]+)*")
FIELDS = {"test_id", "owner", "reason", "since_commit", "tracking_issue"}
COUNTS = ("tests", "failures", "errors", "skipped")
NEXTEST_FAILURE = 100
ASSERTION_FAILURE = "test failure with exit code 101"


def load_registry(path):
    rows = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(rows, list):
        raise ValueError("known-failures must be a list")
    entries = {}
    for row in rows:
        if (
            not isinstance(row, dict) or row.keys() != FIELDS
            or not isinstance(row["test_id"], str) or not TEST_ID.fullmatch(row["test_id"])
            or row["owner"] != "lifecycle"
            or not isinstance(row["reason"], str) or not row["reason"].strip()
            or not row["reason"].isprintable()
            or not isinstance(row["since_commit"], str)
            or not re.fullmatch(r"[0-9a-f]{40}", row["since_commit"])
            or type(row["tracking_issue"]) is not int or row["tracking_issue"] <= 0
        ):
            raise ValueError("invalid known-failures entry")
        test_id = row["test_id"]
        if test_id in entries:
            raise ValueError(f"duplicate known-failures entry {test_id}")
        entries[test_id] = row
    return entries


def check_counts(node, counts):
    for name in COUNTS:
        if node.get(name) != str(counts[name]):
            raise ValueError(f"nextest JUnit has inconsistent {name}")


def outcomes(report):
    root = ET.parse(report).getroot()
    if root.tag != "testsuites":
        raise ValueError("expected a nextest JUnit report")
    results = {}
    totals = Counter()
    for suite in root.findall("testsuite"):
        counts = Counter()
        for case in suite.findall("testcase"):
            binary = suite.get("name")
            name = case.get("name")
            if not binary or not name or case.get("classname") != binary:
                raise ValueError("invalid nextest JUnit test ID")
            test_id = f"{binary} {name}"
            if test_id in results:
                raise ValueError(f"duplicate nextest JUnit test {test_id}")
            counts["tests"] += 1
            terminals = [node for node in case if node.tag in {"error", "failure", "skipped"}]
            if len(terminals) > 1:
                raise ValueError(f"multiple terminal results for {test_id}")
            if not terminals:
                # A flakyFailure or flakyError records a failed attempt before
                # the final pass. A pass on retry still requires removal.
                results[test_id] = "pass"
                continue
            terminal = terminals[0]
            count_key = "skipped" if terminal.tag == "skipped" else terminal.tag + "s"
            counts[count_key] += 1
            attempts = terminals + [
                node for node in case if node.tag in {"rerunFailure", "rerunError"}
            ]
            if terminal.tag == "failure" and all(
                node.get("type") == ASSERTION_FAILURE for node in attempts
            ):
                results[test_id] = "assertion"
            else:
                results[test_id] = terminal.tag
        check_counts(suite, counts)
        totals.update(counts)
    check_counts(root, totals)
    if not results:
        raise ValueError("nextest JUnit contains no tests")
    return results, totals["failures"] + totals["errors"]


def evaluate(status, report, entries, record=None):
    if status not in {0, NEXTEST_FAILURE}:
        return status
    results, failures = outcomes(report)
    if bool(status) != bool(failures):
        raise ValueError("nextest exit status disagrees with its JUnit report")
    unexpected = False
    accepted = 0
    for test_id, result in results.items():
        entry = entries.get(test_id)
        if entry is None:
            continue
        if result == "pass":
            print(f"{test_id} passed. remove from known-failures (#{entry['tracking_issue']}).",
                  file=sys.stderr)
            unexpected = True
        elif result == "assertion":
            print(f"Known failure {test_id} (#{entry['tracking_issue']}). {entry['reason']}",
                  flush=True)
            accepted += 1
        else:
            print(f"{test_id} reported {result}. The known failure requires a Rust test failure.",
                  file=sys.stderr)
            unexpected = True
    if unexpected or failures != accepted:
        return NEXTEST_FAILURE
    if record is not None:
        record(sorted(entries.keys() & results.keys()))
    return 0


def evidence_identity():
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    track = os.environ["TRACK"]
    if revision != os.environ["GITHUB_SHA"] or not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("known-failure evidence checkout revision mismatch")
    if track not in {"am", "eg"}:
        raise ValueError("invalid known-failure evidence track")
    return {
        "revision": revision,
        "track": track,
        "registry": sha256(REGISTRY.read_bytes()).hexdigest(),
    }


def write_evidence(path, **payload):
    metadata = ROOT / "api/target/nextest/binaries-metadata.json"
    identity = evidence_identity()
    identity["archive"] = sha256(metadata.read_bytes()).hexdigest()
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf-8") as output:
        json.dump({**identity, **payload}, output, sort_keys=True)


def run(profile, existing_report, command, evidence=None):
    entries = load_registry(REGISTRY)
    with tempfile.TemporaryDirectory(prefix="nextest-known-failures-") as directory:
        if existing_report is None:
            directory = Path(directory)
            report = directory / "results.xml"
            config = directory / "junit.toml"
            config.write_text(
                f"[profile.{profile}.junit]\npath = {json.dumps(str(report))}\n",
                encoding="utf-8",
            )
            command.extend(["--tool-config-file", f"cma-known-failures:{config}"])
        else:
            report = existing_report
            if report.exists():
                raise ValueError("known-failures requires a fresh nextest JUnit report")
        status = subprocess.run(command, check=False).returncode
        if status < 0:
            return 128 - status

        def record(observed):
            shard_var = "SHARD" if profile == "default" else "CMA_MONGO_COORDINATOR_SHARD"
            write_evidence(evidence, profile=profile, shard=os.environ[shard_var], observed=observed)

        return evaluate(status, report, entries, record if evidence is not None else None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=("default", "mongo-ordinary"), required=True)
    parser.add_argument("--report", type=Path, help="reuse the Mongo retry report")
    parser.add_argument("--evidence", type=Path, help="record registered test IDs from a successful shard")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if args.command[:1] != ["--"] or len(args.command) < 2:
        parser.error("expected -- followed by the nextest command")
    try:
        return run(args.profile, args.report, args.command[1:], args.evidence)
    except (OSError, KeyError, ValueError, ET.ParseError, subprocess.CalledProcessError) as error:
        print(f"Known-failures gate failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
