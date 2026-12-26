"""Credit only the exact nextest package, test binary and passing test ID."""

from dataclasses import dataclass
from io import StringIO
from pathlib import Path
import subprocess
import sys

from evidence_json import evidence_json
from refusals import Refusal, require


def receipt_json(text, label):
    return evidence_json(text, "BOUNDARY-RECEIPT", f"Invalid nextest JSON for {label}")


def executed(output, package, target):
    passed, _ = _run_receipt(output, package, target)
    return passed


def _run_receipt(output, package, target):
    """Validate the event stream and return its passing and skipped names."""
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
    return passed, starts - passed


FILTER_ESCAPES = str.maketrans({
    "\\": r"\\", "/": r"\/", ")": r"\)", ",": r"\,",
    "\n": r"\n", "\r": r"\r", "\t": r"\t", " ": r"\u{20}",
})


def case_filter(names):
    return " or ".join(f"test(={name.translate(FILTER_ESCAPES)})" for name in sorted(names))


@dataclass(frozen=True)
class ListOrRun:
    checkout: object
    package: str
    target: str

    def capture(self, *args, env, label):
        # Keep stdout's record separators intact and decode it only on success.
        result = self.checkout.cargo("nextest", *args, env=env, capture=True, timeout=900,
                                     stderr=subprocess.PIPE, check=False, text=False)
        if result.stderr:
            print(result.stderr.decode("utf-8", errors="replace"), file=sys.stderr, end="")
        require(result.returncode == 0, "BOUNDARY-FAILED",
                f"nextest exited {result.returncode} for {label}")
        try:
            return result.stdout.decode("utf-8")
        except UnicodeDecodeError as error:
            raise Refusal("BOUNDARY-RECEIPT", f"Invalid nextest UTF-8 for {label}") from error

    def list(self, manifest, revision):
        env = self.checkout.environment()
        env["CARGO_TARGET_DIR"] = str(Path(env["CARGO_TARGET_DIR"]) / "nextest-base" / revision)
        label = f"{self.package}::{self.target} at {revision}"
        cases = self._inventory(["--manifest-path", manifest], env=env, label=label)
        return {name for name, item in cases.items() if item["kind"] == "test" and not item["ignored"]}

    def _inventory(self, options, *, env, label):
        binary_id = f"{self.package}::{self.target}"
        output = self.capture("list", "--locked", "-p", self.package, "--test", self.target,
                              *options, "--ignore-default-filter",
                              "--message-format", "json", env=env, label=label)
        data = receipt_json(output, label)
        rows = data.get("rust-suites") if isinstance(data, dict) else None
        require(isinstance(rows, dict) and len(rows) == 1, "BOUNDARY-RECEIPT",
                f"Expected one listed target {label}")
        suite = rows.get(binary_id)
        require(isinstance(suite, dict) and suite.get("binary-id") == binary_id
                and suite.get("package-name") == self.package
                and suite.get("binary-name") == self.target and suite.get("kind") == "test"
                and suite.get("status") == "listed", "BOUNDARY-RECEIPT", f"Expected listed target {label}")
        cases = suite.get("testcases")
        require(isinstance(cases, dict) and type(data.get("test-count")) is int
                and data["test-count"] == len(cases)
                and all(name.strip() and isinstance(item, dict) and type(item.get("ignored")) is bool
                        and item.get("kind") in ("test", "bench")
                        for name, item in cases.items()), "BOUNDARY-RECEIPT", f"Invalid test list for {label}")
        return cases

    def run(self, expected, *, exact=False, features=()):
        env = self.checkout.environment()
        env["NEXTEST_EXPERIMENTAL_LIBTEST_JSON"] = "1"
        label = f"{self.package}::{self.target}"
        options = ["--features", ",".join(features)] if features else []
        # The run stream identifies integration binaries but does not report case kinds.
        cases = self._inventory(options, env=env, label=label)
        benchmarks = {name for name, item in cases.items() if item["kind"] == "bench"}
        required_benchmarks = expected & benchmarks
        require(not required_benchmarks, "BOUNDARY-MISSING",
                f"{label} names benchmarks as required tests {sorted(required_benchmarks)}")
        cmd = ["run", "--locked", "-p", self.package, "--test", self.target,
               "--no-tests=fail", "--no-fail-fast", "--retries", "0", "--ignore-default-filter",
               "--message-format", "libtest-json-plus", "--message-format-version", "0.1", "--color", "never",
               *options]
        if exact:
            cmd += ["-E", case_filter(expected)]
        elif benchmarks:
            cmd += ["-E", f"not ({case_filter(benchmarks)})"]
        output = self.capture(*cmd, env=env, label=label)
        passed, skipped = _run_receipt(output, self.package, self.target)
        runnable = {name for name, item in cases.items() if item["kind"] == "test" and not item["ignored"]}
        require(passed <= runnable, "BOUNDARY-RECEIPT",
                f"{label} credited cases outside the test inventory {sorted(passed - runnable)}")
        listed_ignored = {name for name, item in cases.items() if item["ignored"]}
        # Nextest reports ignored tests even outside an exact case filter.
        # Benchmarks are excluded from the coverage requirement.
        missing_ignored = listed_ignored - benchmarks - skipped
        unexpected_skips = skipped - listed_ignored
        require(not (missing_ignored or unexpected_skips), "BOUNDARY-RECEIPT",
                f"{label} skip names disagree with the test inventory "
                f"(missing {sorted(missing_ignored)}, unexpected {sorted(unexpected_skips)})")
        required = expected if exact else expected | runnable
        require(passed and required <= passed and (not exact or passed == required), "BOUNDARY-MISSING",
                f"{label} missed required tests {sorted(required - passed)}; passed {sorted(passed)}")
        return passed
