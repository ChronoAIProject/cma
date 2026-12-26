"""Credit only the exact nextest package, test binary and passing test ID."""

from dataclasses import dataclass
from io import StringIO
import json
from pathlib import Path
import subprocess
import sys

from refusals import require


def executed(output, package, target):
    prefix = f"{package}::{target}$"
    suite = {"crate": package, "test_binary": target, "kind": "test"}
    starts, passed = set(), set()
    recorded_passes = 0
    completed = False
    # Unicode separators are valid inside strings in LF-delimited JSON.
    for line in StringIO(output):
        row = json.loads(line)
        event = row["event"]
        if row["type"] == "suite" and row.get("nextest") == suite and event in {"ok", "failed"}:
            recorded_passes += row["passed"]
            completed = True
        if row["type"] != "test" or not row["name"].startswith(prefix):
            continue
        name = row["name"][len(prefix):]
        if event == "started":
            starts.add(name)
        elif event == "ok":
            require(name in starts and name not in passed, "BOUNDARY-RECEIPT", f"Unexpected nextest pass event for {name}")
            passed.add(name)
    require(completed and recorded_passes == len(passed), "BOUNDARY-RECEIPT",
            f"Missing or inconsistent execution evidence for {package} integration target {target}")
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
