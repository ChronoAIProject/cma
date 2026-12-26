"""Run the pinned offline TLC release with bounded JVM resources."""
from __future__ import annotations

from dataclasses import asdict, dataclass
import hashlib
import os
from pathlib import Path

from refusals import require
from tool_pins import DATA, VERSION as PINS
import re
import shutil
import subprocess
import time

VERSION = PINS["tlc-release"]
SHA256 = DATA["artifacts"]["common"]["tlc"][1]

INVARIANT = re.compile(r"Error: Invariant (\w+) is violated")
TEMPORAL = re.compile(r"Temporal property (\w+) was violated")
STATES = re.compile(r"(?<![-\w,.])(\d{1,3}(?:,\d{3})+|\d+) distinct states? found\b")
COMPLETE = "Model checking completed. No error has been found."


def tools():
    java = os.environ.get("JAVA", "")
    jar = Path(os.environ.get("TLA2TOOLS", ""))
    require(java and Path(java).is_file() and jar.is_file(), "TOOL-PIN", "Run setup for pinned Java and TLC")
    require(hashlib.sha256(jar.read_bytes()).hexdigest() == SHA256, "TOOL-PIN", f"TLC {VERSION} SHA-256 mismatch")
    return java, str(jar)


@dataclass(frozen=True)
class Result:
    case: str
    expected: str | None
    status: str
    rule: str | None
    states: int | None
    seconds: float
    returncode: int | None
    log: str | None
    control: str | None
    ok: bool

    def as_dict(self):
        return asdict(self)


def blocked(case):
    return Result(case.id, case.expected, "blocked-control", None, None, 0, None,
                  None, case.control, False)


def verdict(output, rc, properties):
    if rc is None:
        return "timeout", None
    if rc == 0 and COMPLETE in output:
        return "pass", None
    if rc == 12:
        matches = set(INVARIANT.findall(output))
        if len(matches) == 1:
            return "violation", next(iter(matches))
    if rc == 13:
        matches = set(TEMPORAL.findall(output))
        if len(matches) == 1:
            return "violation", next(iter(matches))
        if not matches and len(properties) == 1 and "Temporal properties were violated" in output:
            return "violation", properties[0]
    return "tlc-error", None


def run(java, jar, entry, model, case, folder):
    # Prefix directories with the runner's ordinal to keep both a case and
    # another case with the same prefix in separate working directories.
    folder.mkdir()
    cfg = folder / "case.cfg"
    cfg.write_text(case.config(), encoding="utf-8")
    shutil.copyfile(entry, folder / entry.name)
    temp = folder / "tmp"
    temp.mkdir()
    states = temp / "states"
    log = folder / "tlc.log"
    command = [
        java, f"-Xmx{model.heap_mib}m", "-XX:+UseParallelGC",
        f"-XX:ActiveProcessorCount={max(2, model.workers)}", "-XX:-UsePerfData",
        f"-Djava.io.tmpdir={temp}", "-cp", jar, "tlc2.TLC",
        "-workers", str(model.workers), "-seed", "1", "-fp", "1", "-metadir", str(states),
        "-config", cfg.name, entry.name,
    ]
    start = time.monotonic()
    try:
        with log.open("w", encoding="utf-8") as stream:
            rc = subprocess.run(command, cwd=folder, stdin=subprocess.DEVNULL,
                                stdout=stream, stderr=subprocess.STDOUT,
                                timeout=model.timeout_seconds).returncode
    except subprocess.TimeoutExpired:
        rc = None
    finally:
        shutil.rmtree(temp)
    seconds = round(time.monotonic() - start, 2)
    output = log.read_text(encoding="utf-8", errors="replace")
    status, rule = verdict(output, rc, case.properties)
    counts = STATES.findall(output)
    count = int(counts[-1].replace(",", "")) if counts else None
    if count is None and status == "violation" and "is violated by the initial state" in output:
        count = 1
    ok = count is not None and count > 0 and (
        (status == "pass" and case.expected is None)
        or (status == "violation" and rule == case.expected)
    )
    return Result(case.id, case.expected, status, rule, count, seconds, rc, str(log), case.control, ok)
