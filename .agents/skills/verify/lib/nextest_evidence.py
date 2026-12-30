"""Credit only the exact nextest package, test binary and passing test ID."""

from dataclasses import dataclass
from io import StringIO
from pathlib import Path
import subprocess
import sys

from context import FixtureTerminated
from evidence_json import evidence_json
from integration_suites import LAUNCHER_ENV
from refusals import Refusal, require


def receipt_json(text, label):
    return evidence_json(text, "BOUNDARY-RECEIPT", f"Invalid nextest JSON for {label}")


def executed(output, package, target):
    passed, _ = _run_receipt(output, package, target)
    return passed


def _run_receipt(output, package, target, *, run_ignored=None, excluded_ignored=0):
    """Validate the event stream and return its passing and skipped names."""
    prefix = f"{package}::{target}$"
    suite = {"crate": package, "test_binary": target, "kind": "test"}
    starts, passed, skipped = set(), set(), set()
    total = ignored = segment = None
    overlapping_starts = False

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
            if run_ignored is not None and len(starts) != len(passed) + len(skipped):
                overlapping_starts = True
            starts.add(name)
            segment.add(name)
        else:
            # With --run-ignored all, nextest can close a suite segment after
            # a start and report the corresponding outcome in the next segment.
            eligible = starts if run_ignored is not None else segment
            check(event in ("ok", "ignored") and name in eligible and name not in passed and name not in skipped)
            segment.add(name)
            if event == "ok":
                passed.add(name)
            else:
                skipped.add(name)
    # In run-ignored=all, nextest counts every #[ignore] annotation,
    # including excluded benchmarks with no start or result event.
    unpassed = starts - passed
    expected_ignored = len(unpassed) if run_ignored is None else run_ignored + excluded_ignored
    check(segment is None and total == len(starts) + excluded_ignored and ignored == expected_ignored)
    # Integration runs use one test thread. A successful run cannot start a
    # second test before the current result. Preserve skip names for the
    # caller's refusal when nextest announced skipped cases upfront.
    check(not overlapping_starts or unpassed)
    return passed, unpassed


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
    launcher: Path | None = None

    def capture(self, *args, env, label):
        # Keep stdout's record separators intact and decode it only on success.
        settings = dict(capture=True, timeout=900, stderr=subprocess.PIPE, check=False, text=False)
        if self.launcher is None:
            result = self.checkout.cargo("nextest", *args, env=env, **settings)
        else:
            # The supervisor supplies isolated services and their credentials.
            # Pass only the settings needed by the pinned tools and explicit launcher inputs.
            tool_env = {key: env[key] for key in (
                "PATH", "CARGO_HOME", "CARGO_TARGET_DIR", "CARGO_NET_OFFLINE", "CARGO_BUILD_JOBS",
                "RUSTUP_HOME", "RUST_MIN_STACK", "TMPDIR", "RUST_TEST_THREADS", "NEXTEST_TEST_THREADS",
                "NEXTEST_EXPERIMENTAL_LIBTEST_JSON", *LAUNCHER_ENV,
            ) if key in env}
            action, *options = args
            command = [self.launcher, env.get("CARGO", "cargo"), "nextest", action,
                       "--profile", "default", "--user-config-file", "none", *options]
            # Listing a cold base can build the full test binary and both services.
            timeout = 3600 if action == "list" else settings["timeout"]
            try:
                result = self.checkout.supervised(command, env=tool_env, timeout=timeout)
            except (subprocess.TimeoutExpired, FixtureTerminated, KeyboardInterrupt) as error:
                diagnostics = getattr(error, "stderr", None)
                if diagnostics:
                    print(diagnostics.decode("utf-8", errors="replace"), file=sys.stderr, end="")
                raise
        if result.stderr:
            print(result.stderr.decode("utf-8", errors="replace"), file=sys.stderr, end="")
        if result.returncode:
            # Only a completed test run can report ordinary test failures.
            raise Refusal("BOUNDARY-FAILED", f"nextest exited {result.returncode} for {label}",
                          tool_failure=args[0] != "run" or result.returncode != 100)
        try:
            return result.stdout.decode("utf-8")
        except UnicodeDecodeError as error:
            raise Refusal("BOUNDARY-RECEIPT", f"Invalid nextest UTF-8 for {label}") from error

    def list(self, manifest, revision):
        cases = self.list_base(manifest, revision, env=self.checkout.environment())
        return {name for name, item in cases.items() if item["kind"] == "test" and not item["ignored"]}

    def list_base(self, manifest, revision, *, env, options=()):
        env = dict(env, CARGO_TARGET_DIR=str(Path(env["CARGO_TARGET_DIR"]) / "nextest-base" / revision))
        label = f"{self.package}::{self.target} at {revision}"
        return self._inventory(["--manifest-path", manifest, *options], env=env, label=label)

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

    def _execute(self, options, *, env, label, run_ignored=None, excluded_ignored=0):
        env = dict(env, NEXTEST_EXPERIMENTAL_LIBTEST_JSON="1")
        output = self.capture("run", "--locked", "-p", self.package, "--test", self.target,
                              "--no-tests=fail", "--no-fail-fast", "--retries", "0", "--ignore-default-filter",
                              "--message-format", "libtest-json-plus", "--message-format-version", "0.1",
                              "--color", "never", *options, env=env, label=label)
        return _run_receipt(output, self.package, self.target, run_ignored=run_ignored,
                            excluded_ignored=excluded_ignored)

    def run_integration(self, previous, *, env, options=()):
        require(self.launcher, "SUITE-ENVIRONMENT", "Integration test execution needs a fixture launcher")
        label = f"{self.package}::{self.target}" + (" (all features)" if options else "")
        cases = self._inventory(options, env=env, label=label)
        tests = {name for name, item in cases.items() if item["kind"] == "test"}
        ignored = {name for name in tests if cases[name]["ignored"]}
        old_tests = {name for name, item in previous.items() if item["kind"] == "test"}
        newly_ignored = {name for name in old_tests & ignored if not previous[name]["ignored"]}
        require(tests and old_tests <= tests and not newly_ignored, "BOUNDARY-MISSING",
                f"{label}: expected a nonempty test list, missing {sorted(old_tests - tests)}, "
                f"newly ignored {sorted(newly_ignored)}")

        options = [*options, "--run-ignored", "all", "--test-threads", "1"]
        benchmarks = cases.keys() - tests
        if benchmarks:
            options += ["-E", f"not ({case_filter(benchmarks)})"]
        excluded_ignored = sum(cases[name]["ignored"] for name in benchmarks)
        passed, skipped = self._execute(options, env=env, label=label, run_ignored=len(ignored),
                                        excluded_ignored=excluded_ignored)
        require(not skipped and passed == tests, "BOUNDARY-RECEIPT",
                f"{label}: missing {sorted(tests - passed)}, skipped {sorted(skipped)}, "
                f"unlisted passes {sorted(passed - tests)}")
        return {"tests": sorted(passed), "ignored_tests_run": sorted(ignored)}

    def run(self, expected, *, exact=False, features=()):
        env = self.checkout.environment()
        label = f"{self.package}::{self.target}"
        options = ["--features", ",".join(features)] if features else []
        # The run stream identifies integration binaries but does not report case kinds.
        cases = self._inventory(options, env=env, label=label)
        benchmarks = {name for name, item in cases.items() if item["kind"] == "bench"}
        required_benchmarks = expected & benchmarks
        require(not required_benchmarks, "BOUNDARY-MISSING",
                f"{label} names benchmarks as required tests {sorted(required_benchmarks)}")
        if exact:
            options += ["-E", case_filter(expected)]
        elif benchmarks:
            options += ["-E", f"not ({case_filter(benchmarks)})"]
        passed, skipped = self._execute(options, env=env, label=label)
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
