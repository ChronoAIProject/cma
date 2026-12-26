"""Credit only the exact nextest package, test binary and passing test ID."""

from dataclasses import dataclass
from io import StringIO
import json
from pathlib import Path
import subprocess
import sys

from refusals import Refusal, require


def executed(output, package, target):
    prefix = f"{package}::{target}$"
    suite = {"crate": package, "test_binary": target, "kind": "test"}
    starts, passed, skipped = set(), set(), set()
    total = ignored = segment = None

    def check(ok):
        require(ok, "BOUNDARY-RECEIPT", f"Inconsistent nextest events for {package}::{target}")

    def count(row, key):
        value = row.get(key)
        check(type(value) is int and value >= 0)
        return value

    def unique_fields(pairs):
        fields = dict(pairs)
        check(len(fields) == len(pairs))
        return fields

    # With nextest's default ignore policy a skipped case may emit only its
    # start, or both a start and an ignored outcome. The binary can span
    # multiple segments with global counts for test_count and ignored, but
    # each completion reports passes for that segment alone.
    for line in StringIO(output):
        try:
            row = json.loads(line, object_pairs_hook=unique_fields)
        except json.JSONDecodeError as error:
            raise Refusal("BOUNDARY-RECEIPT", f"Invalid nextest JSON for {package}::{target}") from error
        check(isinstance(row, dict))
        event = row.get("event")
        if row.get("type") == "suite":
            check(row.get("nextest") == suite)
            if event == "started":
                check(segment is None)
                size = count(row, "test_count")
                check(total is None or size == total)
                total, segment = size, set()
            else:
                check(event == "ok" and segment and count(row, "failed") == 0)
                omitted = count(row, "ignored")
                check(ignored is None or omitted == ignored)
                check(count(row, "passed") == len(segment & passed))
                ignored, segment = omitted, None
            continue
        name = row.get("name")
        check(segment is not None and row.get("type") == "test" and isinstance(name, str) and name.startswith(prefix))
        name = name[len(prefix):]
        if event == "started":
            check(name and name not in starts)
            starts.add(name)
            segment.add(name)
        else:
            check(event in ("ok", "ignored") and name in segment and name not in passed and name not in skipped)
            if event == "ok":
                passed.add(name)
            else:
                skipped.add(name)
    check(segment is None and total == len(starts) and ignored == len(starts - passed))
    return passed


@dataclass(frozen=True)
class ListOrRun:
    checkout: object
    package: str
    target: str

    def list(self, manifest, revision):
        env = self.checkout.environment()
        env["CARGO_TARGET_DIR"] = str(Path(env["CARGO_TARGET_DIR"]) / "nextest-base" / revision)
        process = self.checkout.cargo("nextest", "list", "--locked", "-p", self.package, "--test", self.target,
                                      "--manifest-path", manifest, "--message-format", "json",
                                      env=env, capture=True, timeout=900)
        rows = json.loads(process.stdout)["rust-suites"]
        matching = [item for item in rows.values()
                    if (item["package-name"], item["binary-name"], item["kind"]) == (self.package, self.target, "test")]
        require(len(matching) == 1 and matching[0]["status"] == "listed", "BOUNDARY-RECEIPT",
                f"Expected one listed target {self.package}::{self.target} at {revision}")
        return {name for name, item in matching[0]["testcases"].items() if not item["ignored"]}

    def run(self, expected, *, exact=False, features=()):
        env = self.checkout.environment()
        env["NEXTEST_EXPERIMENTAL_LIBTEST_JSON"] = "1"
        cmd = ["nextest", "run", "--locked", "-p", self.package, "--test", self.target,
               "--no-tests=fail", "--no-fail-fast", "--retries", "0", "--ignore-default-filter",
               "--message-format", "libtest-json-plus", "--message-format-version", "0.1", "--color", "never"]
        if features:
            cmd += ["--features", ",".join(features)]
        if exact:
            cmd += ["-E", " or ".join(f"test(={name})" for name in sorted(expected))]
        result = self.checkout.cargo(*cmd, env=env, capture=True, stderr=subprocess.PIPE, check=False, timeout=900)
        if result.stderr:
            print(result.stderr, file=sys.stderr, end="")
        require(result.returncode == 0, "BOUNDARY-FAILED",
                f"nextest exited {result.returncode} for {self.package}::{self.target}")
        passed = executed(result.stdout, self.package, self.target)
        require(passed and expected <= passed and (not exact or passed == expected), "BOUNDARY-MISSING",
                f"{self.package}::{self.target} missed required tests {sorted(expected - passed)}; passed {sorted(passed)}")
        return passed
