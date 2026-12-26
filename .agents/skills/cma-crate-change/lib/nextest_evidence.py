"""Credit only the exact nextest package, test binary and passing test ID."""

from dataclasses import dataclass
from io import StringIO
import json
import math
from pathlib import Path
import subprocess
import sys

from refusals import Refusal, require


def receipt_json(text, label):
    def unique_fields(pairs):
        fields = dict(pairs)
        if len(fields) != len(pairs):
            raise ValueError("duplicate field")
        return fields

    def finite(token):
        value = float(token)
        if not math.isfinite(value):
            raise ValueError("non-finite value")
        return value

    try:
        return json.loads(text, object_pairs_hook=unique_fields, parse_float=finite, parse_constant=finite)
    except (ValueError, RecursionError) as error:
        raise Refusal("BOUNDARY-RECEIPT", f"Invalid nextest JSON for {label}") from error


def executed(output, package, target):
    prefix = f"{package}::{target}$"
    suite = {"crate": package, "test_binary": target, "kind": "test"}
    starts, passed, skipped = set(), set(), set()
    total = ignored = segment = None

    def check(ok):
        require(ok, "BOUNDARY-RECEIPT", f"Inconsistent nextest events for {package}::{target}")

    def count(row, key):
        value = row.get(key)
        check(type(value) is int and 0 <= value < 2**64)
        return value

    # With nextest's default ignore policy a skipped case may emit only its
    # start, or both a start and an ignored outcome. The binary can span
    # multiple segments with global counts for test_count and ignored, but
    # each completion reports passes for that segment alone.
    for line in StringIO(output):
        row = receipt_json(line, f"{package}::{target}")
        check(isinstance(row, dict))
        event = row.get("event")
        if event == "ok":
            elapsed = row.get("exec_time")
            check(type(elapsed) in (int, float) and 0 <= elapsed < 2**64)
        if row.get("type") == "suite":
            check(row.get("nextest") == suite)
            if event == "started":
                check(segment is None)
                size = count(row, "test_count")
                check(total is None or size == total)
                total, segment = size, set()
            else:
                check(event == "ok" and segment and count(row, "failed") == 0)
                check(count(row, "measured") == 0)
                # The reporter can emit different unsigned filter counts per
                # segment, including u64::MAX in a skip-only segment.
                count(row, "filtered_out")
                check(not (segment & skipped) or segment & passed)
                omitted = count(row, "ignored")
                check(ignored is None or omitted == ignored)
                check(count(row, "passed") == len(segment & passed))
                ignored, segment = omitted, None
            continue
        name = row.get("name")
        check(segment is not None and row.get("type") == "test" and isinstance(name, str) and name.startswith(prefix))
        name = name[len(prefix):]
        if event == "started":
            check(name.strip() and name not in starts)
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

    def capture(self, *args, **options):
        try:
            return self.checkout.cargo("nextest", *args, capture=True, timeout=900, **options)
        except UnicodeDecodeError as error:
            raise Refusal("BOUNDARY-RECEIPT", f"Invalid nextest text for {self.package}::{self.target}") from error

    def list(self, manifest, revision):
        env = self.checkout.environment()
        env["CARGO_TARGET_DIR"] = str(Path(env["CARGO_TARGET_DIR"]) / "nextest-base" / revision)
        process = self.capture("list", "--locked", "-p", self.package, "--test", self.target,
                               "--manifest-path", manifest, "--message-format", "json", env=env)
        label = f"{self.package}::{self.target} at {revision}"
        data = receipt_json(process.stdout, label)
        rows = data.get("rust-suites") if isinstance(data, dict) else None
        require(isinstance(rows, dict) and len(rows) == 1, "BOUNDARY-RECEIPT",
                f"Expected one listed target {label}")
        suite = next(iter(rows.values()))
        require(isinstance(suite, dict) and suite.get("package-name") == self.package
                and suite.get("binary-name") == self.target and suite.get("kind") == "test"
                and suite.get("status") == "listed", "BOUNDARY-RECEIPT", f"Expected listed target {label}")
        cases = suite.get("testcases")
        require(isinstance(cases, dict) and type(data.get("test-count")) is int
                and data["test-count"] == len(cases)
                and all(name.strip() and isinstance(item, dict) and type(item.get("ignored")) is bool
                        for name, item in cases.items()), "BOUNDARY-RECEIPT", f"Invalid test list for {label}")
        return {name for name, item in cases.items() if not item["ignored"]}

    def run(self, expected, *, exact=False, features=()):
        env = self.checkout.environment()
        env["NEXTEST_EXPERIMENTAL_LIBTEST_JSON"] = "1"
        cmd = ["run", "--locked", "-p", self.package, "--test", self.target,
               "--no-tests=fail", "--no-fail-fast", "--retries", "0", "--ignore-default-filter",
               "--message-format", "libtest-json-plus", "--message-format-version", "0.1", "--color", "never"]
        if features:
            cmd += ["--features", ",".join(features)]
        if exact:
            cmd += ["-E", " or ".join(f"test(={name})" for name in sorted(expected))]
        result = self.capture(*cmd, env=env, stderr=subprocess.PIPE, check=False)
        if result.stderr:
            print(result.stderr, file=sys.stderr, end="")
        require(result.returncode == 0, "BOUNDARY-FAILED",
                f"nextest exited {result.returncode} for {self.package}::{self.target}")
        passed = executed(result.stdout, self.package, self.target)
        require(passed and expected <= passed and (not exact or passed == expected), "BOUNDARY-MISSING",
                f"{self.package}::{self.target} missed required tests {sorted(expected - passed)}; passed {sorted(passed)}")
        return passed
