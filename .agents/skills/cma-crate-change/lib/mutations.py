"""Execute the pinned cargo-mutants check for changed lines or crate acceptance."""
from collections import Counter, defaultdict
import difflib
import os
from pathlib import Path, PurePosixPath
import re
import signal
import stat
import subprocess
import sys
import tempfile
import threading
import time

from evidence_json import evidence_json
from mutation_values import FILENAME as VALUE_INPUT, read_controls, sha256
from refusals import Refusal
from tool_pins import RUST, VERSION as TOOL_VERSION


VERSION = TOOL_VERSION["mutants"]
NEXTEST_VERSION = TOOL_VERSION["nextest"]
RSS_LIMIT_KIB = 2 * 1024 * 1024
POLL_SECONDS = 0.1
MAX_OUTPUT_BYTES = 64 * 1024 * 1024
TEST_SECONDS = 10
BUILD_SECONDS = 90
LIST_SECONDS = 30
CHANGED_SECONDS = 600
ACCEPTANCE_SECONDS = 3600

GENRES = {
    "BinaryOperator": "replace a binary operator",
    "FnValue": "replace a function body with a fixed value",
    "MatchArm": "remove a match arm where a fallback exists",
    "MatchArmGuard": "replace a match guard with true or false",
    "StructField": "remove a struct literal field where a default supplies it",
    "UnaryOperator": "remove a unary operator",
}
TOOL_GAPS = [
    "Numeric literals and arbitrary statement edits have no general operator.",
    "Macro expansions and source with no candidate need independent review.",
    "Candidates depend on the tool's source discovery and built-in exclusions.",
]


def require(condition, code, detail):
    if not condition:
        raise Refusal(code, detail)


def source_files(crate):
    if crate is None:
        return {}
    return {path.relative_to(crate).as_posix(): path.read_text(encoding="utf-8")
            for path in sorted((crate / "src").rglob("*.rs"))}


def package_inputs(crate, api):
    paths = {api / "Cargo.toml", api / "Cargo.lock", crate / "Cargo.toml",
             api / ".config/nextest.toml", api / ".cargo/config", api / ".cargo/config.toml",
             crate / VALUE_INPUT}
    paths.update(path for path in crate.rglob("*.rs") if path.is_file())
    return {path: (path.stat().st_size, path.stat().st_mtime_ns) for path in paths if path.is_file()}


def diff_source_lines(text):
    if not text:
        return []
    return [line + "\n" for line in text.removesuffix("\n").split("\n")]


def diff_lines(before, after, prefix):
    for path in sorted(before.keys() | after.keys()):
        old, new = before.get(path), after.get(path)
        if old == new:
            continue
        # The tool matches logical lines, including a file's last line when it
        # has no trailing newline. A newline-only EOF change has no Rust edit.
        yield from difflib.unified_diff(
            diff_source_lines(old), diff_source_lines(new),
            "/dev/null" if old is None else f"a/{prefix}/{path}",
            "/dev/null" if new is None else f"b/{prefix}/{path}",
        )


def relative_diff(crate, previous):
    """Produce the cargo workspace-relative diff, including untracked source."""
    yield from diff_lines(source_files(previous), source_files(crate), f"crates/{crate.name}")


def process_table():
    """Return PID -> (parent PID, session ID, RSS in KiB, state)."""
    table = {}
    if sys.platform == "linux":
        page_kib = os.sysconf("SC_PAGE_SIZE") // 1024
        for entry in Path("/proc").iterdir():
            if not entry.name.isdecimal():
                continue
            try:
                data = (entry / "stat").read_bytes()
            except (FileNotFoundError, ProcessLookupError, PermissionError):
                continue
            fields = data.rsplit(b")", 1)[1].split()
            table[int(entry.name)] = (int(fields[1]), int(fields[3]),
                                      int(fields[21]) * page_kib, fields[0].decode("ascii"))
    elif sys.platform == "darwin":
        # Darwin's "sess" ps column is a kernel address and can be redacted.
        # Read session IDs with getsid(2). Cargo-mutants and nextest can each
        # put their own children in a different process group in this session.
        result = subprocess.run(["ps", "-axo", "pid=,ppid=,rss=,state="],
                                env=dict(os.environ, LC_ALL="C"), capture_output=True,
                                text=True, check=True, timeout=2)
        for line in result.stdout.splitlines():
            pid, parent, rss, state = line.split()
            pid = int(pid)
            try:
                sid = os.getsid(pid)
            except (ProcessLookupError, PermissionError):
                continue
            table[pid] = (int(parent), sid, int(rss), state)
    else:
        raise Refusal("MUT-WATCHDOG", f"unsupported watchdog platform {sys.platform}")
    require(table.get(os.getpid(), (None, None))[1] == os.getsid(0),
            "MUT-WATCHDOG", "process accounting omitted the supervisor session")
    return table


def live_tree(session, seen):
    try:
        table = process_table()
    except Refusal:
        raise
    except (OSError, ValueError, IndexError, subprocess.SubprocessError) as error:
        raise Refusal("MUT-WATCHDOG", "could not read process accounting") from error
    live = {pid: row for pid, row in table.items() if not row[3].startswith("Z")}
    # A previously observed child may have changed its session or been
    # reparented. Forget gone PIDs between polls to avoid stale ownership.
    seen.intersection_update(live)
    seen.update(pid for pid, row in live.items() if row[1] == session)
    while True:
        children = {pid for pid, row in live.items() if row[0] in seen} - seen
        if not children:
            return {pid: live[pid][2] for pid in seen}
        seen.update(children)


def send_signal(pid, action):
    try:
        os.kill(pid, action)
    except ProcessLookupError:
        pass


def stop_tree(child, seen):
    # Freeze known parents first so they cannot fork while the rest is killed.
    if child.returncode is None:
        send_signal(child.pid, signal.SIGSTOP)
    try:
        for _ in range(4):
            pids = live_tree(child.pid, seen)
            if not pids:
                return
            for pid in pids:
                send_signal(pid, signal.SIGSTOP)
            for pid in pids:
                send_signal(pid, signal.SIGKILL)
            time.sleep(POLL_SECONDS)
        require(not live_tree(child.pid, seen), "MUT-WATCHDOG", "mutation descendants did not stop")
    finally:
        # A damaged accounting route must still stop the root process group and
        # every child positively identified on earlier polls.
        if child.returncode is None:
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                # Darwin can return EPERM when the group is dying.
                pass
            send_signal(child.pid, signal.SIGKILL)
        for pid in seen - {child.pid}:
            try:
                if os.getsid(pid) == child.pid:
                    send_signal(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        try:
            child.wait(timeout=2)
        except subprocess.TimeoutExpired as error:
            raise Refusal("MUT-WATCHDOG", "could not reap the mutation command") from error


def guarded(command, cwd, env, stdout, stderr, label, seconds, rss_limit=RSS_LIMIT_KIB):
    """Run a single command with a deadline and enforce RSS per live process."""
    seen = set()
    deadline = time.monotonic() + seconds
    live_tree(-1, seen)  # An unreadable process table refuses before spawning.
    cancelled = False
    child = None

    def cancelled_by_signal(_signum, _frame):
        nonlocal cancelled
        cancelled = True

    handles_signals = threading.current_thread() is threading.main_thread()
    previous = signal.signal(signal.SIGTERM, cancelled_by_signal) if handles_signals else None
    try:
        try:
            child = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                     stdout=stdout, stderr=stderr, start_new_session=True)
        except OSError as error:
            raise Refusal("MUT-SETUP", f"could not start {label}") from error
        while True:
            require(not cancelled, "MUT-RUNNER", f"{label}: received SIGTERM")
            processes = live_tree(child.pid, seen)
            for pid, rss in processes.items():
                require(rss <= rss_limit, "MUT-RESOURCE",
                        f"{label}: pid {pid} used {rss} KiB RSS (limit {rss_limit} KiB)")
            status = child.poll()
            if status is not None:
                require(not cancelled, "MUT-RUNNER", f"{label}: received SIGTERM")
                require(not live_tree(child.pid, seen), "MUT-RUNNER", f"{label}: command left live descendants")
                require(time.monotonic() <= deadline, "MUT-TIMEOUT", f"{label}: exceeded the deadline")
                require(status not in (-signal.SIGKILL, -signal.SIGXCPU, -signal.SIGXFSZ),
                        "MUT-RESOURCE", f"{label}: command was killed (signal {-status})")
                return status
            remaining = deadline - time.monotonic()
            require(remaining > 0, "MUT-TIMEOUT", f"{label}: exceeded {seconds}s")
            time.sleep(min(remaining, POLL_SECONDS))
    except BaseException:
        if child is not None:
            stop_tree(child, seen)
        raise
    finally:
        if handles_signals:
            signal.signal(signal.SIGTERM, previous)


def safe_path(text):
    return (isinstance(text, str) and text and "\\" not in text
            and all(part not in ("", ".", "..") for part in text.split("/"))
            and not any(ord(char) < 32 for char in text))


def load_json(text, label):
    return evidence_json(text, "MUT-OUTPUT", f"{label}: invalid JSON")


def require_output_file(path, label):
    try:
        info = path.lstat()
    except OSError as error:
        raise Refusal("MUT-OUTPUT", f"{label}: missing or unreadable output") from error
    require(stat.S_ISREG(info.st_mode) and info.st_size <= MAX_OUTPUT_BYTES,
            "MUT-OUTPUT", f"{label}: expected a bounded regular file")


def read_output(path, label):
    require_output_file(path, label)
    try:
        return path.read_bytes().decode("utf-8")
    except (OSError, UnicodeError) as error:
        raise Refusal("MUT-OUTPUT", f"{label}: missing or unreadable output") from error


def coordinates(span, label):
    require(isinstance(span, dict), "MUT-OUTPUT", f"{label}: invalid span")
    points = []
    for end in ("start", "end"):
        point = span.get(end)
        require(isinstance(point, dict), "MUT-OUTPUT", f"{label}: invalid span point")
        line, column = point.get("line"), point.get("column")
        require(type(line) is int and type(column) is int and min(line, column) > 0,
                "MUT-OUTPUT", f"{label}: invalid line or column")
        points.append((line, column))
    require(points[0] < points[1], "MUT-OUTPUT", f"{label}: empty or reversed span")
    return tuple(points)


def validate_mutant(mutant, package):
    require(isinstance(mutant, dict), "MUT-OUTPUT", "malformed mutation candidate")
    name, file, genre = (mutant.get(key) for key in ("name", "file", "genre"))
    require(mutant.get("package") == package and safe_path(file) and file.endswith(".rs")
            and file.startswith(f"crates/{package}/") and isinstance(name, str)
            and isinstance(genre, str) and genre in GENRES
            and isinstance(mutant.get("replacement"), str) and "function" in mutant,
            "MUT-OUTPUT", "invalid mutation candidate metadata")
    start, end = coordinates(mutant.get("span"), name)
    require(name.startswith(f"{file}:{start[0]}:{start[1]}: ") and "\n" not in name,
            "MUT-OUTPUT", "mutation name disagrees with its source span")
    function = mutant["function"]
    if function is not None:
        require(isinstance(function, dict) and isinstance(function.get("function_name"), str)
                and function["function_name"] and isinstance(function.get("return_type"), str),
                "MUT-OUTPUT", f"{name}: invalid function metadata")
        first, last = coordinates(function.get("span"), name)
        require(first <= start < end <= last, "MUT-OUTPUT", f"{name}: mutation outside function")
    return {key: mutant[key] for key in ("name", "package", "file", "function",
                                         "span", "replacement", "genre")}


def candidate_map(value, package):
    require(isinstance(value, list), "MUT-OUTPUT", "mutation candidate list is not an array")
    result = {}
    for candidate in value:
        mutant = validate_mutant(candidate, package)
        name = mutant["name"]
        require(name not in result, "MUT-OUTPUT", f"duplicate mutation candidate: {name}")
        result[name] = mutant
    return result


def source_functions(inventory, sources):
    functions = inventory.functions
    for name, function in functions.items():
        require(safe_path(function.file) and f"src/{function.file}" in sources,
                "MUT-SETUP", f"{name}: inventory source file is missing")
        lines = sources[f"src/{function.file}"].split("\n")
        require(1 <= function.start <= function.body <= function.end <= len(lines)
                and function.text.rstrip("\n") == "\n".join(lines[function.start - 1:function.end]),
                "MUT-SETUP", f"{name}: inventory source span does not match its snapshot")
    return functions


def changed_functions(functions, original):
    # Line shifts alone do not change an item. Changes inside a macro
    # invocation are visible through the compiler's expansion field.
    changed = {}
    for name, function in functions.items():
        previous = original.get(name)
        if previous is None or (
            function.file, function.text, function.expansion
        ) != (
            previous.file, previous.text, previous.expansion
        ):
            changed[name] = function
    return changed


def owning_function(mutant, by_file, prefix):
    function = mutant["function"]
    if function is None or not mutant["file"].startswith(prefix):
        return None
    file = mutant["file"][len(prefix):]
    first, last = coordinates(function["span"], mutant["name"])
    method = function["function_name"].rsplit("::", 1)[-1].removeprefix("r#")
    choices = [name for name, span in by_file.get(file, ())
               if first[0] <= span.body <= last[0] == span.end
               and name.rsplit("::", 1)[-1].removeprefix("r#") == method]
    return choices[0] if len(choices) == 1 else None


def source_findings(sources, before=None):
    findings = []
    marker = re.compile(r"#\s*!?\s*\[\s*(?:cfg_attr\s*\([^]]*?)?mutants\s*::\s*skip\b")
    for file, text in sorted(sources.items()):
        matches = list(marker.finditer(text))
        if not matches:
            continue
        if before is not None and before.get(file) == text:
            continue
        for match in matches:
            line = text.count("\n", 0, match.start()) + 1
            findings.append({"file": file, "line": line, "kind": "mutation_skip_marker"})
    return findings


def collect_scope(report, mutants, functions, wanted):
    by_file = defaultdict(list)
    for name, function in functions.items():
        by_file[function.file].append((name, function))
    prefix = f"crates/{report['crate']}/src/"
    matched = set()
    for name, mutant in mutants.items():
        owner = owning_function(mutant, by_file, prefix)
        if owner in wanted:
            matched.add(owner)
        if owner is None:
            report["unmapped_mutants"].append(name)
        report["mutants"].append({
            "name": name, "function": owner, "file": mutant["file"],
            "line": mutant["span"]["start"]["line"], "genre": mutant["genre"],
            "replacement": mutant["replacement"], "status": "not_run",
        })
        # The replacement and the original operator are part of the pinned
        # mutant identity. Do not start these potentially unbounded loops.
        if mutant["genre"] == "BinaryOperator" and mutant["replacement"] == "*=":
            report["quarantined_mutants"].append(name)
            report["mutants"][-1]["status"] = "quarantined"
        report["operator_counts"][mutant["genre"]] += 1
    report["matched_functions"] = sorted(matched)
    report["unmatched_functions"] = sorted(wanted.keys() - matched)
    if report["unmatched_functions"]:
        report["reviewer_follow_up"].append("Review functions with no matched mutation by hand.")
    if report["unmapped_mutants"]:
        report["reviewer_follow_up"].append("Check mutation candidates with no unique compiler function.")
    if report["quarantined_mutants"]:
        report["reviewer_follow_up"].append(
            "Analyze multiplication-assignment mutations with a separately approved resource limit."
        )


def phase_status(phase, label):
    status = phase.get("process_status")
    if isinstance(status, str):
        require(status in ("Success", "Timeout", "Other"), "MUT-OUTPUT", f"{label}: invalid phase status")
        return status, None
    require(isinstance(status, dict) and len(status) == 1, "MUT-OUTPUT", f"{label}: invalid phase status")
    kind, code = next(iter(status.items()))
    require(kind in ("Failure", "Signalled") and type(code) is int and code > 0,
            "MUT-OUTPUT", f"{label}: invalid phase exit code")
    return kind, code


def validate_phases(outcome, label):
    phases = outcome.get("phase_results")
    require(isinstance(phases, list) and 1 <= len(phases) <= 2
            and all(isinstance(phase, dict) for phase in phases)
            and [phase.get("phase") for phase in phases] in (["Build"], ["Build", "Test"]),
            "MUT-OUTPUT", f"{label}: invalid phase sequence")
    statuses = []
    for phase in phases:
        duration = phase.get("duration")
        argv = phase.get("argv")
        require(type(duration) in (int, float) and 0 <= duration < 2**64
                and isinstance(argv, list) and len(argv) > 3 and all(isinstance(arg, str) for arg in argv)
                and argv[1:3] == ["nextest", "run"] and "--locked" in argv
                and ("--no-run" in argv) == (phase["phase"] == "Build"),
                "MUT-OUTPUT", f"{label}: invalid phase receipt")
        statuses.append(phase_status(phase, label))
    require(len(statuses) == (2 if statuses[0][0] == "Success" else 1),
            "MUT-OUTPUT", f"{label}: test phases disagree with the build result")
    return statuses


def test_receipt(log, label, package, *, cargo_json=False):
    # Nextest can return 100 for an execution error as well as a test
    # failure. Require complete suite/test receipts and a normal libtest
    # failure footer before crediting a catch.
    counts = Counter()
    expected = {}
    finished = set()
    started = set()
    completed = {}
    failures = {}
    # Avoid splitting application text on Unicode line-separator characters.
    for line in log.split("\n"):
        if not line.startswith("{"):
            continue
        # Nextest forwards Cargo's build stream before emitting test events.
        # The merged cargo-mutants log can interleave the compiler stream with
        # Cargo's progress text. Original-build errors are parsed separately.
        if cargo_json and not expected and line.startswith('{"reason":'):
            continue
        event = load_json(line, f"{label}: test event")
        require(isinstance(event, dict), "MUT-OUTPUT", f"{label}: invalid test event")
        event_type, action = event.get("type"), event.get("event")
        if event_type == "suite":
            meta = event.get("nextest")
            require(isinstance(meta, dict) and meta.get("crate") == package
                    and all(isinstance(meta.get(key), str) and meta[key] for key in ("test_binary", "kind")),
                    "MUT-OUTPUT", f"{label}: invalid test suite")
            suite = (meta["crate"], meta["kind"], meta["test_binary"])
            if action == "started":
                total = event.get("test_count")
                require(suite not in expected and type(total) is int and total > 0,
                        "MUT-OUTPUT", f"{label}: invalid suite start")
                expected[suite] = total
                continue
            require(action in ("ok", "failed") and suite in expected and suite not in finished,
                    "MUT-OUTPUT", f"{label}: invalid suite completion")
            keys = ("passed", "failed", "ignored", "measured", "filtered_out")
            numbers = {key: event.get(key) for key in keys}
            require(all(type(value) is int and value >= 0 for value in numbers.values()),
                    "MUT-OUTPUT", f"{label}: invalid suite totals")
            require(numbers["ignored"] == numbers["filtered_out"] == 0, "MUT-RUNNER",
                    f"{label}: one or more tests were skipped")
            require(numbers["measured"] == 0, "MUT-RUNNER",
                    f"{label}: a benchmark was reported as test evidence")
            require(numbers["passed"] + numbers["failed"] == expected[suite]
                    and (action == "failed") == (numbers["failed"] > 0),
                    "MUT-OUTPUT", f"{label}: inconsistent suite totals")
            finished.add(suite)
            counts.update(numbers)
        elif event_type == "test":
            name = event.get("name")
            require(isinstance(name, str) and name, "MUT-OUTPUT", f"{label}: invalid test name")
            if action == "started":
                require(name not in started, "MUT-OUTPUT", f"{label}: duplicate test start")
                started.add(name)
                continue
            require(name not in completed and action in ("ok", "failed", "ignored", "timeout"),
                    "MUT-OUTPUT", f"{label}: invalid test completion")
            require(action != "timeout", "MUT-TIMEOUT", f"{label}: {name} timed out")
            require(action != "ignored", "MUT-RUNNER", f"{label}: {name} was skipped")
            if action == "failed":
                output = event.get("stdout")
                require(isinstance(output, str)
                        and re.search(r"^test result: FAILED\. 0 passed; 1 failed;", output, re.M),
                        "MUT-RUNNER", f"{label}: {name} failed without a normal libtest exit")
                failures[name] = output
            completed[name] = action
        else:
            raise Refusal("MUT-OUTPUT", f"{label}: unknown test event")
    totals = Counter(completed.values())
    require(expected and finished == expected.keys()
            and started == {name for name, result in completed.items() if result != "ignored"}
            and (totals["ok"], totals["failed"], totals["ignored"])
            == (counts["passed"], counts["failed"], counts["ignored"]),
            "MUT-OUTPUT", f"{label}: missing or inconsistent test receipts")
    require(counts["passed"] + counts["failed"] > 0, "MUT-RUNNER", f"{label}: zero executed tests")
    tests = {}
    for name in completed:
        suites = [(binary, kind) for _, kind, binary in expected if name.startswith(f"{package}::{binary}$")]
        tests[name] = suites[0] if len(suites) == 1 else (None, None)
    return tests, failures


def scenario_log_path(output, name, label, subdir="log"):
    require(safe_path(name) and len(PurePosixPath(name).parts) == 2
            and PurePosixPath(name).parts[0] == subdir,
            "MUT-OUTPUT", f"{label}: invalid scenario {subdir} path")
    path = output / name
    require(path.resolve().is_relative_to(output.resolve()), "MUT-OUTPUT",
            f"{label}: scenario {subdir} escapes the run directory")
    return path


def test_output(log, label, package, *, cargo_json=False, diagnostics=""):
    # Classify native abort or signal before libtest receipt parsing. Cargo-
    # mutants only sees nextest's aggregate exit code when a test dies.
    process_log = log + "\n" + diagnostics
    if re.search(r"^\s*(?:SIGKILL|SIGXCPU|SIGXFSZ|OOM)(?:\s|\[)", process_log, re.M):
        raise Refusal("MUT-RESOURCE", f"{label}: nextest reported a killed test")
    if re.search(r"^\s*(?:TIMEOUT|TERMINATING)(?:\s|\[)", process_log, re.M):
        raise Refusal("MUT-TIMEOUT", f"{label}: nextest reported a timed-out test")
    if re.search(r"^\s*(?:SIG[A-Z0-9]+|ABORT|EXEC FAIL)(?:\s|\[)", process_log, re.M):
        raise Refusal("MUT-RUNNER", f"{label}: nextest reported an abnormal test exit")
    return test_receipt(log, label, package, cargo_json=cargo_json)


def scenario_result(outcome, output, label, package, baseline_tests, *, cargo_json=False):
    statuses = validate_phases(outcome, label)
    for kind, code in statuses:
        if kind == "Timeout":
            raise Refusal("MUT-TIMEOUT", f"{label}: a phase timed out")
        if kind == "Signalled" or (kind == "Failure" and code in (137, 152, 153)):
            raise Refusal("MUT-RESOURCE", f"{label}: a phase was killed")
    require(all(kind != "Other" for kind, _ in statuses), "MUT-RUNNER", f"{label}: unknown process exit")
    require(statuses[0] == ("Success", None), "MUT-BUILD", f"{label}: cargo build phase failed")
    status = statuses[1]
    if status == ("Failure", 101):
        raise Refusal("MUT-BUILD", f"{label}: cargo build failed during the test phase")
    require(status in (("Success", None), ("Failure", 100)), "MUT-RUNNER",
            f"{label}: nextest did not complete the tests (exit {status[1] or status[0]})")
    log = read_output(scenario_log_path(output, outcome.get("log_path"), label), label)
    tests, failures = test_output(log, label, package, cargo_json=cargo_json)
    if baseline_tests is None:
        require(status == ("Success", None) and not failures, "MUT-BASELINE",
                f"{label}: the unmutated crate failed its tests")
        summary = "Success"
    else:
        require(tests == baseline_tests, "MUT-RUNNER", f"{label}: tests ran on a different test set")
        require((status == ("Failure", 100)) == bool(failures), "MUT-OUTPUT",
                f"{label}: test failure disagrees with the phase exit")
        summary = "CaughtMutant" if failures else "MissedMutant"
    require(outcome.get("summary") == summary, "MUT-OUTPUT", f"{label}: invalid scenario summary")
    return summary, tests


def check_run(output, expected, report, returncode, replay=None):
    path = output / "outcomes.json"
    if returncode not in (0, 2, 3, 4):
        raise Refusal("MUT-RUNNER", f"cargo-mutants campaign failed (exit {returncode})")
    planned = candidate_map(load_json(read_output(output / "mutants.json", "campaign list"),
                                     "campaign list"), report["crate"])
    require(planned == expected, "MUT-OUTPUT", "campaign did not receive the selected candidate set")
    value = load_json(read_output(path, "campaign outcomes"), "campaign outcomes")
    require(isinstance(value, dict) and value.get("cargo_mutants_version") == VERSION
            and isinstance(value.get("start_time"), str) and value["start_time"]
            and isinstance(value.get("end_time"), str) and value["end_time"]
            and isinstance(value.get("outcomes"), list) and value["outcomes"],
            "MUT-OUTPUT", "invalid or unfinished outcome document")
    counts = ("total_mutants", "caught", "missed", "unviable", "timeout", "success")
    require(all(type(value.get(key)) is int and value[key] >= 0 for key in counts),
            "MUT-OUTPUT", "invalid campaign totals")
    baseline, *outcomes = value["outcomes"]
    require(isinstance(baseline, dict) and baseline.get("scenario") == "Baseline",
            "MUT-OUTPUT", "campaign has no baseline")
    baseline_summary, tests = scenario_result(
        baseline, output, "baseline", report["crate"], None, cargo_json=replay is not None,
    )
    report["baseline"] = {"status": baseline_summary, "tests": len(tests)}
    receipts = {}
    log_paths = {baseline.get("log_path")}
    diff_paths = set()
    for outcome in outcomes:
        require(isinstance(outcome, dict) and isinstance(outcome.get("scenario"), dict)
                and set(outcome["scenario"]) == {"Mutant"}, "MUT-OUTPUT", "invalid campaign scenario")
        mutant = validate_mutant(outcome["scenario"]["Mutant"], report["crate"])
        name = mutant["name"]
        require(name not in receipts and expected.get(name) == mutant,
                "MUT-OUTPUT", f"unexpected or repeated outcome: {name}")
        log_path = outcome.get("log_path")
        require(safe_path(log_path) and log_path not in log_paths,
                "MUT-OUTPUT", f"{name}: missing or repeated scenario log")
        log_paths.add(log_path)
        if replay is not None:
            diff_path = outcome.get("diff_path")
            require_output_file(scenario_log_path(output, diff_path, name, "diff"), name)
            require_output_file(scenario_log_path(output, log_path, name), name)
            require(diff_path not in diff_paths, "MUT-OUTPUT", f"{name}: repeated scenario diff")
            diff_paths.add(diff_path)
        receipts[name] = outcome
    require(receipts.keys() == expected.keys() and value["total_mutants"] == len(expected),
            "MUT-OUTPUT", "campaign omitted one or more planned mutants")
    failures = []
    build_refusals = []
    for item in report["mutants"]:
        name = item["name"]
        if name not in receipts:
            continue
        try:
            summary, _ = scenario_result(
                receipts[name], output, name, report["crate"], tests, cargo_json=replay is not None,
            )
        except Refusal as error:
            item["status"] = error.code
            item["detail"] = str(error)
            outcome = receipts[name]
            if (error.code == "MUT-BUILD" and outcome.get("summary") == "Unviable"
                    and validate_phases(outcome, name) == [("Failure", 101)]):
                report["generated_build_refusals"] += 1
                if replay is not None:
                    build_refusals.append((item, error))
                    continue
            failures.append(error)
        else:
            item["status"] = "caught" if summary == "CaughtMutant" else "missed"
    actual = Counter(item["status"] for item in report["mutants"])
    report["caught"], report["missed"] = actual["caught"], actual["missed"]
    if failures:
        raise failures[0]
    require(value["caught"] == actual["caught"] and value["missed"] == actual["missed"]
            and value["unviable"] == len(build_refusals)
            and value["caught"] + value["missed"] + value["unviable"] == len(expected)
            and value["timeout"] == value["success"] == 0
            and returncode == (2 if actual["missed"] else 0),
            "MUT-OUTPUT", "campaign exit or totals disagree with its outcomes")
    if replay is not None:
        replay.prepare(expected, baseline, build_refusals)
    for item, original_error in build_refusals:
        name = item["name"]
        try:
            if not replay.replay(expected[name], receipts[name], item, tests):
                item["replacement_refusal"] = {"code": original_error.code, "detail": str(original_error)}
                failures.append(original_error)
                continue
        except Refusal as error:
            item["replacement_refusal"] = {"code": error.code, "detail": str(error)}
            if error.code == "MUT-MISSED":
                report["missed_typed"] += 1
            raise
        item["generated_status"] = item["status"]
        item["status"] = "caught_typed"
        item.pop("detail", None)
        report["caught_typed"] += 1
    if replay is not None and replay.workspace is not None:
        replay.restored_baseline(tests)
    if failures:
        raise failures[0]
    if actual["missed"]:
        names = [item["name"] for item in report["mutants"] if item["status"] == "missed"]
        raise Refusal("MUT-MISSED", f"{actual['missed']} surviving mutants: " + ", ".join(names))


def command_output(command, api, env, directory, label, deadline, *, read=True):
    with (directory / f"{label}.stdout").open("w+b") as stdout, (
        directory / f"{label}.stderr"
    ).open("wb") as stderr:
        remaining = deadline - time.monotonic()
        require(remaining > 0, "MUT-TIMEOUT", f"{label}: campaign deadline expired")
        status = guarded(command, api, env, stdout, stderr, label, remaining)
    return status, read_output(directory / f"{label}.stdout", label) if read and status == 0 else ""


def campaign(crate, diff, functions, wanted, report, seconds):
    api = crate.parents[1]
    require(crate.parent.name == "crates" and (crate / "Cargo.toml").is_file()
            and (api / "Cargo.toml").is_file() and (api / "Cargo.lock").is_file(),
            "MUT-SETUP", "expected a locked workspace package at api/crates/NAME")
    original_inputs = package_inputs(crate, api)
    values, controls = read_controls(crate)
    evidence_root = os.environ.get("CMA_MUTATION_EVIDENCE_DIR")
    if values is not None and evidence_root is None:
        evidence_root = api / "target" / "cma-crate-change" / "mutation-evidence"
    if evidence_root is not None:
        evidence_root = Path(evidence_root).resolve()
        require(not evidence_root.is_relative_to(api) or evidence_root.is_relative_to(api / "target"),
                "MUT-SETUP", "raw mutation evidence must be outside the copied API inputs")
        evidence_root.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="formal-mutations-") as workspace:
        directory = Path(workspace).resolve()
        require(not directory.is_relative_to(api), "MUT-SETUP",
                "mutation scratch directory must sit outside the copied API workspace")
        scratch = directory / "scratch"
        scratch.mkdir()
        if evidence_root is not None:
            directory = Path(tempfile.mkdtemp(prefix=f"{crate.name}-{report['mode']}-", dir=evidence_root))
            report["raw_evidence"] = str(directory)
        if values is not None:
            (directory / "mutation-values.json").write_text(values, encoding="utf-8")
            report["replacement_inputs_sha256"] = sha256(values)
            from mutation_replay import BUILD_JSON, Replay
        target = str(Path(workspace).resolve() / "target")
        env = dict(os.environ, CARGO_TARGET_DIR=target, CARGO_BUILD_BUILD_DIR=target,
                   CARGO_BUILD_JOBS="1", CARGO_INCREMENTAL="0", CARGO_TERM_COLOR="never",
                   CARGO_MUTANTS_JOBS="1", CARGO_MUTANTS_TRACE_LEVEL="info",
                   NEXTEST_TEST_THREADS="1", NEXTEST_EXPERIMENTAL_LIBTEST_JSON="1",
                   RUST_TEST_THREADS="1", RUST_MIN_STACK="33554432", RUSTC_WRAPPER="",
                   RUSTC_WORKSPACE_WRAPPER="", RUST_BACKTRACE="1" if values else "0", RUST_LIB_BACKTRACE="0",
                   INSTA_UPDATE="no", INSTA_FORCE_PASS="0", TMPDIR=str(scratch), TMP=str(scratch), TEMP=str(scratch))
        env.setdefault("RUSTUP_TOOLCHAIN", RUST["workspace"])
        # A parent Make/Cargo server can otherwise supply extra job tokens.
        for key in ("CARGO_MAKEFLAGS", "MAKEFLAGS", "MFLAGS"):
            env.pop(key, None)
        cargo = env.get("CARGO", "cargo")
        nice = max(0, 10 - os.getpriority(os.PRIO_PROCESS, 0))
        invocation = (["nice", "-n", str(nice)] if nice else []) + [cargo]
        deadline = time.monotonic() + seconds

        def run(args, label, limit=LIST_SECONDS, *, read=True):
            end = min(time.monotonic() + limit, deadline)
            return command_output(invocation + args, api, env, directory, label, end, read=read)

        status, version = run(["mutants", "--version"], "mutants-version")
        require(status == 0 and version.strip() == f"cargo-mutants {VERSION}",
                "MUT-PIN", f"cargo-mutants {VERSION} is required")
        status, version = run(["nextest", "--version"], "nextest-version")
        require(status == 0 and re.match(rf"^cargo-nextest {re.escape(NEXTEST_VERSION)}(?:\s|$)", version),
                "MUT-PIN", f"cargo-nextest {NEXTEST_VERSION} is required for test receipts")

        common = ["mutants", "-p", crate.name, "--no-config", "--colors=never",
                  "--skip-calls-defaults=false", "--output", str(directory), "--cargo-arg=--locked"]
        if diff is not None:
            diff_file = directory / "change.diff"
            diff_file.write_text(diff, encoding="utf-8")
            common += ["--in-diff", str(diff_file)]
        status, raw = run([*common, "--list", "--json"], "list")
        require(status == 0, "MUT-RUNNER", f"cargo-mutants could not list candidates (exit {status})")

        # 27.1.0 emits no stdout with a successful, empty diff selection.
        if not raw.strip() and diff is not None:
            message = read_output(directory / "list.stderr", "list diagnostics").strip()
            require(message.removeprefix("INFO ").strip()
                    in ("", "No mutants to filter", "Diff changes no Rust source files", "Diff file is empty"),
                    "MUT-OUTPUT", "missing candidate list with unexpected diagnostics")
            mutants = {}
        else:
            mutants = candidate_map(load_json(raw, "exact candidate list"), crate.name)
        collect_scope(report, mutants, functions, wanted)
        require(not report["quarantined_mutants"], "MUT-QUARANTINED",
                "omitted hazardous mutants: " + ", ".join(report["quarantined_mutants"]))
        require(mutants, "MUT-ZERO-SELECTED", f"{crate.name}: zero mutations selected for {report['mode']}")
        if diff is not None:
            require(not report["unmatched_functions"], "MUT-UNMATCHED",
                    "no mutation candidate for changed functions: " + ", ".join(report["unmatched_functions"]))

        cargo_args = ["--build-jobs=1", "--profile=default", "--user-config-file=none"]
        execution = [*common, "--copy-target=false", "--jobserver=false", "--jobs=1", "--baseline=run",
                     f"--timeout={TEST_SECONDS}", f"--build-timeout={BUILD_SECONDS}", "--test-tool=nextest",
                     "--test-package", crate.name]
        if values is not None:
            execution += ["--leak-dirs", "--cap-lints=false"]
            cargo_args.append(BUILD_JSON)
        execution += [f"--cargo-arg={arg}" for arg in cargo_args]
        test_args = ["--test-threads=1", "--no-tests=fail", "--retries=0", "--no-fail-fast",
                     "--ignore-default-filter", "--show-progress=none", "--status-level=all",
                     "--message-format=libtest-json-plus", "--message-format-version=0.1"]
        execution += [f"--cargo-test-arg={arg}" for arg in test_args]
        status, _ = run(execution, "execution", seconds, read=False)
        require(package_inputs(crate, api) == original_inputs, "MUT-SETUP",
                "workspace or package inputs changed during the campaign")
        replay = Replay(api, scratch, directory / "mutants.out", env, invocation, deadline, report,
                        functions, wanted, controls, ["--locked", *cargo_args], test_args) if values else None
        check_run(directory / "mutants.out", mutants, report, status, replay)
        require(package_inputs(crate, api) == original_inputs
                and (not values or (crate / VALUE_INPUT).read_bytes() == values.encode("utf-8")),
                "MUT-SETUP", "workspace or package inputs changed during mutation replay")


def evidence(crate, mode):
    return {
        "crate": crate.name, "mode": mode, "status": "pending", "cargo_mutants": VERSION,
        "cargo_nextest": NEXTEST_VERSION, "operators": GENRES.copy(),
        "operator_counts": dict.fromkeys(GENRES, 0), "tool_gaps": list(TOOL_GAPS),
        "changed_files": [], "changed_functions": [], "removed_functions": [], "matched_functions": [],
        "unmatched_functions": [], "unmapped_mutants": [], "quarantined_mutants": [],
        "static_findings": [], "reviewer_follow_up": [], "mutants": [], "baseline": None,
        "caught": 0, "caught_typed": 0, "generated_build_refusals": 0, "missed": 0, "missed_typed": 0,
    }


def checked(crate, mode, inventory, previous=None, original=None):
    crate = Path(crate).resolve()
    report = evidence(crate, mode)
    try:
        sources = source_files(crate)
        functions = source_functions(inventory, sources)
        if mode == "changed":
            before = source_files(previous)
            require(previous is None or (previous / "src").is_dir(), "MUT-SETUP",
                    "base package snapshot has no source directory")
            old = source_functions(original, before)
            wanted = changed_functions(functions, old)
            report["changed_files"] = sorted(file for file in before.keys() | sources.keys()
                                             if before.get(file) != sources.get(file))
            report["changed_functions"] = sorted(wanted)
            report["removed_functions"] = sorted(old.keys() - functions.keys())
            if report["removed_functions"]:
                report["reviewer_follow_up"].append("Review removed functions and their callers.")
            report["static_findings"] = source_findings(sources, before)
            if report["static_findings"]:
                report["reviewer_follow_up"].append("Review source markers that can suppress mutation candidates.")
                raise Refusal("MUT-STATIC", "mutation-skip marker in changed source")
            diff = "".join(diff_lines(before, sources, f"crates/{crate.name}"))
            if not wanted:
                if diff:
                    report["reviewer_follow_up"].append("Review Rust source edits outside inventoried bodies.")
                    spec_files = {f"src/{spec.file}" for snapshot in (inventory, original)
                                  for spec in getattr(snapshot, "specs", {}).values()}
                    runtime_files = {f"src/{fn.file}" for fn in (*functions.values(), *old.values())}
                    require(set(report["changed_files"]) <= spec_files - runtime_files,
                            "MUT-ZERO-SELECTED", f"{crate.name}: Rust edits select zero inventoried bodies")
                report["status"] = "no_changed_bodies"
                return report
            require(diff, "MUT-ZERO-SELECTED", f"{crate.name}: no Rust source diff for changed functions")
        else:
            wanted = functions
            diff = None
            report["static_findings"] = source_findings(sources)
            report["reviewer_follow_up"].append(
                "Run independent hand edits of the public surface before accepting this crate."
            )
        if report["static_findings"]:
            report["reviewer_follow_up"].append("Review source markers that can suppress mutation candidates.")
            raise Refusal("MUT-STATIC", "mutation-skip marker in package source")
        campaign(crate, diff, functions, wanted, report,
                 CHANGED_SECONDS if mode == "changed" else ACCEPTANCE_SECONDS)
        require(source_files(crate) == sources, "MUT-SETUP", "candidate source changed during the campaign")
    except (OSError, UnicodeError, OverflowError, Refusal) as error:
        if not isinstance(error, Refusal):
            error = Refusal("MUT-SETUP", f"{crate.name}: could not read inputs or prepare the run")
        report["status"] = "refused"
        report["code"] = error.code
        error.fields["mutation_report"] = report
        raise error
    report["status"] = "passed"
    return report


def announce(report):
    typed = f"{report['caught_typed']} caught with typed replacements, " if report["caught_typed"] else ""
    missed_typed = f", {report['missed_typed']} typed replacements without a required catch" if report["missed_typed"] else ""
    print(f"{report['crate']}: mutation {report['mode']} {report['status']}, "
          f"{report['caught']} generated edits caught, {typed}{report['missed']} missed{missed_typed}, "
          f"{len(report['unmatched_functions'])} unmatched functions")
    for name in report["unmatched_functions"]:
        print(f"  No mutation candidate: {name}")
    for finding in report["static_findings"]:
        print(f"  {finding['file']}:{finding['line']}: {finding['kind']}")
    for action in report["reviewer_follow_up"]:
        print(f"  Review: {action}")


def selected(crate, previous, inventory, original):
    """Execute and check candidates on changed lines in one affected crate."""
    previous = Path(previous).resolve() if previous is not None else None
    return run_and_announce(crate, "changed", inventory, previous, original)


def acceptance(crate, inventory):
    """Execute an explicit full-crate campaign and return its review evidence."""
    return run_and_announce(crate, "acceptance", inventory)


def run_and_announce(crate, mode, inventory, previous=None, original=None):
    try:
        report = checked(crate, mode, inventory, previous, original)
    except Refusal as error:
        announce(error.fields["mutation_report"])
        raise
    announce(report)
    return report
