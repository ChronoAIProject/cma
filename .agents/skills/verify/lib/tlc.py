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
JAVA_BUILD = re.escape(PINS["java"])
JAVA_FLAGS_LINE = re.compile(r"(?m)^[ \t]*-XX:.*$")
JAVA_HEAP_FLAG = re.compile(r"(?<!\S)-XX:MaxHeapSize=\S+")
JAVA_RUNTIME = re.compile(rf"OpenJDK Runtime Environment Temurin-{JAVA_BUILD} \(build {JAVA_BUILD}(?:-LTS)?\)")
TLC_BANNER = re.compile(rf"TLC2 Version {re.escape(PINS['tlc'])} of .+")
STARTUP_LINE = re.compile(r"(?m)^[ \t]*(?:OpenJDK Runtime Environment |TLC2 Version |Running .* Model-Checking ).*$")
TLC_PROFILE = re.compile(
    r"Running breadth-first search Model-Checking with fp (?P<fp>[0-9]+) and seed (?P<seed>-?[0-9]+) "
    r"with (?P<workers>[0-9]+) workers? on (?P<cores>[0-9]+) cores? "
    r"with (?P<heap>[1-9][0-9]{0,3})MB heap and [0-9]+MB offheap memory(?: .*)?"
)
SEED = "1"
FINGERPRINT = "1"
JAVA_OPTIONS = {"JDK_JAVA_OPTIONS", "JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS"}

NUM = r"(?:0|[1-9]\d{0,2}(?:,\d{3})+|[1-9]\d*)"
COMPLETE = "Model checking completed. No error has been found."
COMPLETE_LINE = re.compile(r"(?m)^Model checking completed\. No error has been found\.\s*$")
INVARIANT_BEHAVIOR = re.compile(r"(?m)^Error: Invariant (\w+) is violated\.\s*$")
INVARIANT_INITIAL = re.compile(r"(?m)^Error: Invariant (\w+) is violated by the initial state(?::|\.)?\s*$")
TEMPORAL_NAMED = re.compile(r"(?m)^(?:Error: )?Temporal property (\w+) was violated\.?\s*$")
TEMPORAL_PLURAL = re.compile(r"(?m)^Error: Temporal properties were violated\.?\s*$")
VERDICT_LINES = (COMPLETE_LINE, INVARIANT_BEHAVIOR, INVARIANT_INITIAL, TEMPORAL_NAMED, TEMPORAL_PLURAL)
ERROR_LINE = re.compile(r"(?m)^[ \t]*Error:.*$")
BEHAVIOR_HEADER = re.compile(r"^Error: The behavior up to this point is:\s*$")
COUNTER_EXAMPLE = re.compile(r"^Error: The following behavior constitutes a counter-example:\s*$")
BACK_TO_STATE = re.compile(r"^Error: Back to state \d+(?::.*|\.)?\s*$")
STUTTERING = re.compile(r"^Error: Stuttering\.?\s*$")
INIT_PREFIX = "Finished computing initial states:"
INIT_SUMMARY = re.compile(rf"^Finished computing initial states:\s*({NUM}) distinct states? generated\b.*$")
PROGRESS_LINE = re.compile(
    rf"^Progress\(\d+\) at [^\r\n]+?:\s*({NUM}) states? generated(?: \({NUM} s/min\))?,"
    rf"\s*({NUM}) distinct states? found(?: \({NUM} ds/min\))?,"
    rf"\s*({NUM}) states? left on queue\.?\s*$"
)
SUMMARY_LINE = re.compile(
    rf"^({NUM}) states? generated,\s*({NUM}) distinct states? found,\s*({NUM}) states? left on queue\.?\s*$"
)
STATS_LIKE = re.compile(
    r"(?:^Progress\(|distinct states? found|states? generated|states? left on queue)",
    re.IGNORECASE,
)


def tools():
    java = os.environ.get("JAVA", "")
    jar = Path(os.environ.get("TLA2TOOLS", ""))
    require(java and Path(java).is_file() and os.access(java, os.X_OK) and jar.is_file(),
            "TOOL-PIN", "Run setup for pinned Java and TLC")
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


def _unexpected_error_lines(output, allowed_patterns):
    for match in ERROR_LINE.finditer(output):
        line = match.group(0).strip()
        if not any(pattern.fullmatch(line) for pattern in allowed_patterns):
            return True
    return False


def verdict(output, rc, properties, invariants):
    if rc is None:
        return "timeout", None
    # TLC emits verdicts at the start of a line and before its final totals.
    final_seen = False
    for raw_line in output.splitlines():
        line = raw_line.lstrip(" \t")
        if (line != raw_line or final_seen) and any(pattern.fullmatch(line) for pattern in VERDICT_LINES):
            return "tlc-error", None
        final_seen = final_seen or SUMMARY_LINE.fullmatch(line) is not None
    if rc == 0:
        if (len(COMPLETE_LINE.findall(output)) == 1 and not ERROR_LINE.search(output)
                and not TEMPORAL_NAMED.search(output)):
            return "pass", None
        return "tlc-error", None
    if rc == 12:
        if COMPLETE_LINE.search(output) or TEMPORAL_NAMED.search(output) or TEMPORAL_PLURAL.search(output):
            return "tlc-error", None
        initial = INVARIANT_INITIAL.findall(output)
        matches = initial + INVARIANT_BEHAVIOR.findall(output)
        if len(matches) == 1:
            rule = matches[0]
            allowed = (INVARIANT_INITIAL,) if initial else (INVARIANT_BEHAVIOR, BEHAVIOR_HEADER)
            if rule in invariants and not _unexpected_error_lines(output, allowed):
                return "violation", rule
        return "tlc-error", None
    if rc == 13:
        if (COMPLETE_LINE.search(output) or INVARIANT_BEHAVIOR.search(output)
                or INVARIANT_INITIAL.search(output)):
            return "tlc-error", None
        matches = TEMPORAL_NAMED.findall(output)
        unnamed = len(TEMPORAL_PLURAL.findall(output))
        if unnamed > 1:
            return "tlc-error", None
        if len(matches) == 1:
            rule = matches[0]
            if rule not in properties:
                return "tlc-error", None
        elif not matches and unnamed == 1 and len(properties) == 1:
            rule = properties[0]
        else:
            return "tlc-error", None
        allowed = (
            re.compile(rf"^Error: Temporal property {re.escape(rule)} was violated\.?$"),
            TEMPORAL_PLURAL,
            BEHAVIOR_HEADER,
            COUNTER_EXAMPLE,
            BACK_TO_STATE,
            STUTTERING,
        )
        if not _unexpected_error_lines(output, allowed):
            return "violation", rule
    return "tlc-error", None


def parse_states(output, status, rule, rc):
    """Parse TLC progress/summary state counters; reject malformed or incomplete stats."""
    init_states = None
    last_progress = None
    final_summary = None
    for raw_line in output.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if line.startswith(INIT_PREFIX):
            match = INIT_SUMMARY.match(line)
            if match is None or init_states is not None or last_progress is not None or final_summary is not None:
                return None, False
            init_states = int(match.group(1).replace(",", ""))
            continue
        if not STATS_LIKE.search(line):
            continue
        summary = SUMMARY_LINE.fullmatch(line)
        match = summary or PROGRESS_LINE.fullmatch(line)
        if match is None or final_summary is not None:
            return None, False
        generated, distinct, queued = (int(group.replace(",", "")) for group in match.groups())
        if distinct > generated or (init_states is not None and (init_states == 0 or distinct < init_states)):
            return None, False
        if last_progress is not None:
            previous_generated, previous_distinct = last_progress
            if generated < previous_generated or distinct < previous_distinct:
                return None, False
        if summary:
            if queued > distinct:
                return None, False
            final_summary = (distinct, queued)
        else:
            last_progress = (generated, distinct)

    if final_summary is not None:
        distinct, queued = final_summary
        return distinct, status != "pass" or queued == 0
    if (last_progress is None and rc == 12 and status == "violation" and rule
            and (init_states is None or init_states > 0)
            and any(m.group(1) == rule for m in INVARIANT_INITIAL.finditer(output))):
        return 1, True
    return None, False


def profile_matches(output, model):
    # Require one ordered startup before the case verdict.
    jvm, banner, tlc = output.partition("\nTLC2 Version ")
    if not banner:
        return False
    version, _, tlc = tlc.partition("\n")
    banner_line = banner[1:] + version
    profile_line, _, _ = tlc.partition("\n")
    java = next((line for line in jvm.splitlines() if line.startswith("OpenJDK Runtime Environment ")), "")
    if not JAVA_RUNTIME.fullmatch(java) or not TLC_BANNER.fullmatch(banner_line):
        return False
    if STARTUP_LINE.findall(output) != [java, banner_line, profile_line]:
        return False
    if any(pattern.search(jvm) for pattern in VERDICT_LINES):
        return False
    heap = JAVA_HEAP_FLAG.findall(jvm)
    late_heap = any(JAVA_HEAP_FLAG.search(line) for line in JAVA_FLAGS_LINE.findall(tlc))
    if heap != [f"-XX:MaxHeapSize={model.heap_mib * 2**20}"] or late_heap:
        return False
    profile = TLC_PROFILE.fullmatch(profile_line)
    return profile is not None and (
        profile["fp"] == FINGERPRINT
        and profile["seed"] == SEED
        and profile["workers"] == str(model.workers)
        and profile["cores"] == str(max(2, model.workers))
        and int(profile["heap"]) <= model.heap_mib
    )


def case_outcome(output, rc, case):
    status, rule = verdict(output, rc, case.properties, case.invariants)
    count, stats_ok = parse_states(output, status, rule, rc)
    ok = stats_ok and count is not None and count > 0 and (
        (status == "pass" and case.expected is None)
        or (status == "violation" and rule == case.expected)
    )
    return status, rule, count, ok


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
        java, "-showversion", "-XX:+PrintCommandLineFlags", f"-Xmx{model.heap_mib}m", "-XX:+UseParallelGC",
        f"-XX:ActiveProcessorCount={max(2, model.workers)}", "-XX:-UsePerfData",
        f"-Djava.io.tmpdir={temp}", "-cp", jar, "tlc2.TLC",
        "-workers", str(model.workers), "-seed", SEED, "-fp", FINGERPRINT, "-metadir", str(states),
        "-config", cfg.name, entry.name,
    ]
    env = {key: value for key, value in os.environ.items() if key not in JAVA_OPTIONS}
    start = time.monotonic()
    try:
        with log.open("w", encoding="utf-8") as stream:
            rc = subprocess.run(command, cwd=folder, stdin=subprocess.DEVNULL,
                                stdout=stream, stderr=subprocess.STDOUT,
                                timeout=model.timeout_seconds, env=env).returncode
    except subprocess.TimeoutExpired:
        rc = None
    finally:
        shutil.rmtree(temp)
    seconds = round(time.monotonic() - start, 2)
    output = log.read_text(encoding="utf-8", errors="replace")
    status, rule, count, ok = case_outcome(output, rc, case)
    if ok and not profile_matches(output, model):
        status, rule, count, ok = "profile-mismatch", None, None, False
    return Result(case.id, case.expected, status, rule, count, seconds, rc, str(log), case.control, ok)
