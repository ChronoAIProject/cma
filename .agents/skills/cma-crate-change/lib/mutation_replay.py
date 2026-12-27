"""Replay a registered FnValue in cargo-mutants' own verified scratch copy."""
from dataclasses import dataclass
import difflib
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import stat
import time

from mutation_assertions import (
    ASSERTION_METHODS, RUSTC_COMMIT, assertion_origin, assertion_site, has_clippy_condition,
)
from mutation_values import MARKER, apply_original_diff, constructor, offsets, sha256
from mutations import (
    BUILD_SECONDS, TEST_SECONDS, command_output, coordinates, load_json,
    read_output, require, safe_path, scenario_log_path, test_output,
)
from refusals import Refusal
from tool_pins import RUST


MUTATION_DIFF = "diff"
BUILD_JSON = "--cargo-message-format=json"
MISSING_DEFAULT = re.compile(r"^the trait bound `.+: Default` is not satisfied$")
SOURCE_LIMIT = 32 * 1024 * 1024
TREE_FILES = 30_000
TREE_BYTES = 512 * 1024 * 1024


def build_requirement(condition, name, detail):
    require(condition, "MUT-BUILD", f"{name}: {detail}")


def original_edit(mutant, function, source, raw_diff):
    name = mutant["name"]
    start, end = coordinates(mutant["span"], name)
    fn_start, fn_end = coordinates(mutant["function"]["span"], name)
    build_requirement(
        "\r" not in source and MARKER.strip() not in source and not function.expansion
        and fn_start[0] <= function.start <= function.body <= start[0]
        and end <= fn_end and fn_end[0] == function.end,
        name, "the generated body is not a unique direct-source function",
    )
    try:
        before, after = offsets(source, (start, end))
        opening_bound, closing = offsets(source, ((function.body, 1), fn_end))
        original = source[:before] + mutant["replacement"] + MARKER + source[after:]
        from_diff = apply_original_diff(raw_diff, source, mutant["file"])
    except ValueError as error:
        raise Refusal("MUT-BUILD", f"{name}: could not verify the generated edit") from error
    description = name.removeprefix(f"{mutant['file']}:{start[0]}:{start[1]}: ")
    build_requirement(
        fn_start < start and original == from_diff and raw_diff.split("\n", 2)[1] == "+++ " + description
        and source[closing - 1:closing] == "}"
        and not source[after:closing - 1].strip()
        and before < after < closing
        and source[opening_bound:before].rstrip().endswith("{"),
        name, "generated diff does not match a whole function body at the exact span",
    )
    return original, before, after


def matching_diagnostic(message, mutant, lines):
    code = message.get("code")
    code = code.get("code") if isinstance(code, dict) else None
    text = message.get("message")
    if not isinstance(text, str):
        return False
    generated = mutant["replacement"]
    missing = constructor(generated)
    if code == "E0277" and "Default::default()" in generated and MISSING_DEFAULT.fullmatch(text):
        token = "Default::default()"
    elif (code == "E0599" and missing and text.startswith("no ")
          and f" named `{missing[1]}` found for " in text):
        token = missing[1]
    else:
        return False
    start, _ = coordinates(mutant["span"], mutant["name"])
    line, column = start
    spans = message.get("spans")
    if not isinstance(spans, list) or not all(isinstance(span, dict) for span in spans):
        return False
    highlights = [span for span in spans if span.get("is_primary") is True]
    if len(highlights) != 1:
        return False
    span = highlights[0]
    first, last = span.get("column_start"), span.get("column_end")
    if not (span.get("file_name") == mutant["file"] and span.get("expansion") is None
            and span.get("line_start") == span.get("line_end") == line
            and type(first) is int and type(last) is int
            and column <= first < last <= column + len(generated)):
        return False
    return (lines[line - 1][first - 1:last - 1] == token
            and span.get("text") == [{
                "text": lines[line - 1], "highlight_start": first, "highlight_end": last,
            }])


def read_build_messages(log, label):
    messages = [load_json(line, f"{label}: compiler event")
                for line in log.split("\n") if line.startswith("{")]
    require(all(isinstance(message, dict) and message.get("reason") in (
        "compiler-message", "compiler-artifact", "build-script-executed", "build-finished",
    ) for message in messages), "MUT-OUTPUT", f"{label}: unexpected compiler event")
    return messages


def is_build_finished(messages, success):
    finished = [row for row in messages if row.get("reason") == "build-finished"]
    return (len(finished) == 1 and messages[-1] is finished[0]
            and set(finished[0]) == {"reason", "success"}
            and finished[0]["success"] is success)


def verify_original_error(log, raw_diff, mutant, original, manifest, argv):
    name = mutant["name"]
    prefix = f"\n*** {name}\n\n*** mutation diff:\n{raw_diff}\n\n*** {' '.join(argv)}\n"
    footer = "\n*** result: Failure(101)\n"
    build_requirement(log.startswith(prefix) and log.endswith(footer), name,
                      "the original build log does not bind the exact edit and command")
    build = log[len(prefix):-len(footer)]
    build_requirement(not re.search(
        r"(?mi)^(?:error: (?!could not compile `|command `)|internal compiler error|"
        r"\s*(?:SIG[A-Z0-9]+|OOM|ABORT|TIMEOUT|TERMINATING)\b)", build,
    ), name, "the original build reported an infrastructure or unrelated error")
    messages = read_build_messages(build, name)
    build_requirement(is_build_finished(messages, False), name,
                      "the original build has no complete compiler failure receipt")
    errors = []
    for row in messages:
        if row.get("reason") != "compiler-message":
            continue
        message = row.get("message")
        build_requirement(isinstance(message, dict) and message.get("level") in (
            "error", "warning", "note", "help", "failure-note",
        ), name, "invalid compiler diagnostic")
        if message.get("level") == "error":
            errors.append(row)
    lines = original.split("\n")
    build_requirement(
        errors and all(row.get("manifest_path") == str(manifest)
                       and matching_diagnostic(row["message"], mutant, lines) for row in errors),
        name, "rustc did not exclusively reject missing Default or a missing constructor in this edit",
    )
    return [row["message"]["code"]["code"] for row in errors]


def tree_hashes(root, deadline):
    """Capture content hashes without following links or reading build outputs."""
    files = {}
    count = size = 0
    for parent, directories, names in os.walk(root, onerror=raise_io_error):
        require(time.monotonic() < deadline, "MUT-TIMEOUT", "mutation copy check exceeded the deadline")
        for name in sorted(directories + names):
            path = Path(parent) / name
            mode = path.lstat().st_mode
            require(stat.S_ISDIR(mode) or stat.S_ISREG(mode),
                    "MUT-BUILD", f"non-regular input in mutation copy: {path.relative_to(root)}")
            count += 1
            require(count <= TREE_FILES, "MUT-BUILD", "mutation copy has too many input entries")
            relative = path.relative_to(root)
            if stat.S_ISREG(mode):
                size += path.stat().st_size
                require(size <= TREE_BYTES, "MUT-BUILD", "mutation copy exceeds the source size limit")
                with path.open("rb") as handle:
                    files[relative] = hashlib.file_digest(handle, "sha256").hexdigest()
            else:
                files[relative] = None
    return files


def raise_io_error(error):
    raise error


@dataclass
class Replay:
    api: Path
    scratch: Path
    output: Path
    env: dict
    invocation: list
    deadline: float
    report: dict
    functions: dict
    wanted: dict
    controls: dict
    cargo_args: list
    test_args: list

    def prepare(self, expected, baseline, build_refusals):
        """Resolve rows to the selected list before trying any repaired edits."""
        by_key = {}
        for item in self.report["mutants"]:
            name = item["name"]
            mutant = expected[name]
            if mutant["genre"] == "FnValue" and item["function"] in self.wanted:
                key = item["function"], mutant["file"], mutant["replacement"]
                by_key.setdefault(key, []).append(name)
        self.by_name = {}
        refused = {item["name"] for item, _ in build_refusals}
        for key, row in self.controls.items():
            if row.function not in self.wanted:
                # With --in-diff, a retained row may belong to an unchanged
                # function. Acceptance has no such out-of-scope rows.
                if self.report["mode"] == "changed":
                    continue
                raise Refusal("MUT-BUILD", f"{row.function}: unknown replacement function")
            names = by_key.get(key, [])
            function = self.wanted[row.function]
            require(len(names) == 1 and names[0] in refused
                    and sha256(function.text.rstrip("\n")) == row.function_sha256,
                    "MUT-BUILD", f"{row.function} with {row.generated}: stale or ambiguous replacement input")
            self.by_name[names[0]] = row

        build_argv, test_argv = (phase["argv"] for phase in baseline["phase_results"])
        self.baseline_build_argv = build_argv
        package = self.report["crate"]
        package_flag = f"--package={package}@"
        require(len(build_argv) > 5 and build_argv[5].startswith(package_flag)
                and len(build_argv[5]) > len(package_flag)
                and build_argv[1:] == ["nextest", "run", "--no-run", "--verbose",
                                       build_argv[5], *self.cargo_args]
                and test_argv[1:] == ["nextest", "run", "--verbose", build_argv[5],
                                      *self.cargo_args, *self.test_args],
                "MUT-OUTPUT", "baseline command differs from configured mutation test scope")
        flags = [flag for flag in self.cargo_args if flag != BUILD_JSON]
        self.build_args = self.invocation + build_argv[1:6] + [*flags, BUILD_JSON]
        self.run_args = self.invocation + test_argv[1:5] + flags + self.test_args
        self.workspace = None
        self.assertion_env = None

    def open_copy(self):
        candidates = sorted(self.scratch.glob(f"cargo-mutants-{self.api.name}-*.tmp"))
        require(len(candidates) == 1 and not candidates[0].is_symlink() and candidates[0].is_dir(),
                "MUT-BUILD", "could not identify the unique cargo-mutants workspace copy")
        workspace = candidates[0]
        snapshot = tree_hashes(workspace, self.deadline)
        # Everything used for this replay must come from the original copy.
        # A path rewrite, a symlink, or a test that writes inputs makes the
        # snapshot ineligible for replay.
        for file, digest in snapshot.items():
            require(time.monotonic() < self.deadline, "MUT-TIMEOUT",
                    "mutation copy comparison exceeded the deadline")
            source = self.api / file
            if digest is None:
                require(source.resolve() == source and source.is_dir(),
                        "MUT-BUILD", f"mutation copy has an unexpected directory: {file}")
                continue
            require(source.resolve() == source and source.is_file()
                    and source.stat().st_size == (workspace / file).stat().st_size,
                    "MUT-BUILD", f"mutation copy has an unexpected input: {file}")
            with source.open("rb") as handle:
                require(hashlib.file_digest(handle, "sha256").hexdigest() == digest,
                        "MUT-BUILD", f"mutation copy changed input bytes: {file}")
        package = Path("crates") / self.report["crate"]
        needed = {Path("Cargo.toml"), Path("Cargo.lock"), package / "Cargo.toml"}
        needed.update(path.relative_to(self.api) for path in (self.api / package).rglob("*.rs"))
        needed.update(Path(file) for file in (".cargo/config", ".cargo/config.toml", ".config/nextest.toml")
                      if (self.api / file).is_file())
        require(needed <= snapshot.keys(), "MUT-BUILD", "mutation copy omitted a package or test input")
        self.workspace = workspace
        self.snapshot = snapshot

    def check_copy(self, expected):
        require(tree_hashes(self.workspace, self.deadline) == expected,
                "MUT-SETUP", "mutation replay changed workspace inputs beyond its registered body")

    def phase(self, args, folder, phase, limit, receipt, *, env=None):
        receipt[phase] = {"argv": args, "stdout": f"{phase}.stdout", "stderr": f"{phase}.stderr"}
        self.write_receipt(folder, receipt)
        status, _ = command_output(args, self.workspace, self.env if env is None else env, folder, phase,
                                   min(self.deadline, time.monotonic() + limit), read=False)
        receipt[phase]["exit"] = status
        self.write_receipt(folder, receipt)
        if status < 0 or status in (137, 152, 153):
            raise Refusal("MUT-RESOURCE", f"{phase} was killed (exit {status})")
        return status

    def write_receipt(self, folder, receipt):
        (folder / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")

    def require_built(self, folder, label, phase="build"):
        messages = read_build_messages(read_output(folder / f"{phase}.stdout", label), label)
        manifest = self.workspace / "crates" / self.report["crate"] / "Cargo.toml"
        require(is_build_finished(messages, True) and any(
            row.get("reason") == "compiler-artifact" and row.get("manifest_path") == str(manifest)
            and row.get("fresh") is False for row in messages
        ), "MUT-OUTPUT", f"{label}: expected the package to build from the edited source")
        return messages

    def test_results(self, folder, label, phase="test"):
        stdout = read_output(folder / f"{phase}.stdout", label)
        stderr = read_output(folder / f"{phase}.stderr", label)
        return test_output(stdout, label, self.report["crate"], diagnostics=stderr)

    def assertion_environment(self):
        if self.assertion_env is None:
            driver = shutil.which("clippy-driver", path=self.env.get("PATH"))
            require(driver and Path(driver).is_absolute(), "MUT-PIN",
                    "the pinned workspace Clippy driver is required for typed witnesses")
            env = dict(self.env)
            env["RUSTUP_TOOLCHAIN"] = RUST["workspace"]
            root = self.output.parent
            launcher = self.invocation[:-1]
            status, raw = command_output([*launcher, driver, "-vV"], self.workspace, env, root, "assertion-compiler",
                                         min(self.deadline, time.monotonic() + 10))
            require(status == 0 and f"release: {RUST['workspace']}" in raw.splitlines()
                    and f"commit-hash: {RUSTC_COMMIT}" in raw.splitlines(),
                    "MUT-PIN", "the Clippy driver is not from the pinned workspace compiler")
            (root / "clippy.toml").write_text(
                f"disallowed-methods = {json.dumps(ASSERTION_METHODS)}\n", encoding="utf-8",
            )
            clippy_args = [
                "--no-deps", "-Aclippy::all", "--force-warn=clippy::disallowed_methods",
                "--check-cfg=cfg(clippy,values())", "--force-warn=unexpected_cfgs",
            ]
            env.update(RUSTC_WORKSPACE_WRAPPER=driver, CLIPPY_CONF_DIR=str(root),
                       CLIPPY_ARGS="__CLIPPY_HACKERY__".join(clippy_args))
            self.assertion_env = env
        return self.assertion_env

    def witness_artifact(self, messages, binary, label):
        manifest = str(self.workspace / "crates" / self.report["crate"] / "Cargo.toml")
        artifacts = [row for row in messages if row.get("reason") == "compiler-artifact"
                     and row.get("manifest_path") == manifest
                     and isinstance(row.get("target"), dict) and row["target"].get("kind") == ["test"]
                     and row["target"].get("name") == binary and row.get("fresh") is False]
        require(len(artifacts) == 1 and isinstance(artifacts[0].get("package_id"), str)
                and isinstance(artifacts[0].get("executable"), str), "MUT-OUTPUT",
                f"{label}: expected one freshly built witness executable")
        return artifacts[0]

    def witness_executable_digest(self, artifact, label):
        executable = Path(artifact["executable"])
        require(executable.resolve() == executable
                and executable.is_relative_to(Path(self.env["CARGO_TARGET_DIR"]))
                and executable.is_file(), "MUT-OUTPUT", f"{label}: invalid witness executable")
        with executable.open("rb") as handle:
            return hashlib.file_digest(handle, "sha256").hexdigest()

    def verify_witness_command(self, folder, phase, artifact, digest, case, label):
        log = read_output(folder / f"{phase}.stderr", label)
        # Nextest's pinned verbose receipt includes the executable and case.
        commands = re.findall(r"^ +command: (.+)$", log, re.M)
        expected = [artifact["executable"], "--exact", case, "--nocapture"]
        matches = 0
        for command in commands:
            try:
                matches += shlex.split(command) == expected
            except ValueError as error:
                raise Refusal("MUT-OUTPUT", f"{label}: malformed nextest command") from error
        require(matches == 1 and self.witness_executable_digest(artifact, label) == digest,
                "MUT-OUTPUT", f"{label}: nextest did not run the freshly built witness executable")

    def verify_assertion(self, folder, label, receipt, expected, baseline, test, site, output, artifact):
        binary, _ = baseline[test]
        case = test.split("$", 1)[1]
        env = self.assertion_environment()
        status = self.phase(self.build_args, folder, "assertion-build", BUILD_SECONDS, receipt, env=env)
        self.check_copy(expected)
        require(status == 0, "MUT-RUNNER", f"{label}: assertion provenance build failed (exit {status})")
        messages = self.require_built(folder, label, "assertion-build")
        proven = self.witness_artifact(messages, binary, label)
        require(all(proven.get(key) == artifact.get(key) for key in ("target", "profile", "features")),
                "MUT-OUTPUT", f"{label}: assertion provenance build changed the witness target or profile")
        require(not has_clippy_condition(messages, proven), "MUT-RUNNER",
                f"{label}: registered integration target uses cfg(clippy)")
        origin = assertion_origin(messages, proven, site, self.report["crate"])
        require(origin is not None, "MUT-RUNNER",
                f"{label}: no standard assertion expansion at {site.location}")
        require(site.has_assertion_backtrace(output, binary, case), "MUT-RUNNER",
                f"{label}: the normal test did not panic in the assertion implementation")
        digest = self.witness_executable_digest(proven, label)
        status = self.phase(self.run_args, folder, "assertion-test", TEST_SECONDS, receipt, env=env)
        self.check_copy(expected)
        require(status == 100, "MUT-RUNNER", f"{label}: assertion provenance test did not fail (exit {status})")
        tests, failures = self.test_results(folder, label, "assertion-test")
        output = failures.get(test, "")
        require(tests == baseline and assertion_site(output, test, self.report["crate"],
                                                     self.workspace, self.snapshot) == site
                and site.has_assertion_backtrace(output, binary, case),
                "MUT-RUNNER", f"{label}: assertion provenance test did not reproduce the same assertion failure")
        self.verify_witness_command(folder, "assertion-test", proven, digest, case, label)
        receipt["assertion_origin"] = dict(origin, executable=proven["executable"], executable_sha256=digest)

    def replay(self, mutant, outcome, item, baseline_tests):
        name = mutant["name"]
        control = self.by_name.get(name)
        if control is None:
            return False
        label = f"fixed value for {name}"
        build_requirement(control.test in baseline_tests and baseline_tests[control.test][1] == "test",
                          label, "registered integration test did not pass in the unedited baseline")
        if self.workspace is None:
            self.open_copy()
        path = self.workspace / mutant["file"]
        require(path.resolve() == path and path.stat().st_nlink == 1 and path.stat().st_size <= SOURCE_LIMIT,
                "MUT-BUILD", f"{label}: the mutation source is not an isolated regular file")
        saved = path.read_bytes()
        source = saved.decode("utf-8")
        require(sha256(source) == self.snapshot.get(Path(mutant["file"])), "MUT-SETUP",
                f"{label}: the scratch source changed before replay")
        raw_diff_path = scenario_log_path(self.output, outcome.get("diff_path"), label, MUTATION_DIFF)
        raw_diff = read_output(raw_diff_path, label)
        log = read_output(scenario_log_path(self.output, outcome.get("log_path"), label), label)
        function = self.functions[control.function]
        original, before, after = original_edit(mutant, function, source, raw_diff)
        manifest = self.workspace / "crates" / self.report["crate"] / "Cargo.toml"
        argv = outcome["phase_results"][0]["argv"]
        require(argv == self.baseline_build_argv,
                "MUT-OUTPUT", f"{label}: original build command differs from baseline")
        diagnostics = verify_original_error(log, raw_diff, mutant, original, manifest,
                                            argv)
        replacement = source[:before] + control.expression + source[after:]
        build_requirement(replacement != source and control.expression != mutant["replacement"],
                          label, "replacement changes no source")
        diff = "".join(difflib.unified_diff(source.splitlines(True), replacement.splitlines(True),
                                           f"a/{mutant['file']}", f"b/{mutant['file']}"))
        digest = sha256(json.dumps(mutant, sort_keys=True, ensure_ascii=True) + "\n" + sha256(source))
        folder = self.output.parent / f"replacement-{digest}"
        folder.mkdir()
        (folder / "replacement.diff").write_text(diff, encoding="utf-8")
        receipt = {
            "status": "pending", "id": digest, "candidate": mutant, "function": control.function,
            "evidence_dir": folder.name, "generated_status": "MUT-BUILD",
            "source_sha256": sha256(source), "function_sha256": control.function_sha256,
            "original_diff": outcome["diff_path"], "original_log": outcome["log_path"],
            "original_diagnostics": diagnostics, "replacement": control.expression,
            "replacement_diff_sha256": sha256(diff), "reason": control.reason, "expected_test": control.test,
        }
        item["typed_replacement"] = receipt
        expected = dict(self.snapshot)
        expected[Path(mutant["file"])] = sha256(replacement)
        try:
            path.write_bytes(replacement.encode("utf-8"))
            self.check_copy(expected)
            build = self.phase(self.build_args, folder, "build", BUILD_SECONDS, receipt)
            build_requirement(build == 0, label, f"typed replacement does not build (exit {build})")
            messages = self.require_built(folder, label)
            binary, _ = baseline_tests[control.test]
            artifact = self.witness_artifact(messages, binary, label)
            executable_digest = self.witness_executable_digest(artifact, label)
            self.check_copy(expected)
            status = self.phase(self.run_args, folder, "test", TEST_SECONDS, receipt)
            self.check_copy(expected)
            require(status in (0, 100), "MUT-RUNNER", f"{label}: nextest exited {status}")
            tests, failures = self.test_results(folder, label)
            require(tests == baseline_tests, "MUT-RUNNER", f"{label}: different test set from baseline")
            require((status == 100) == bool(failures), "MUT-OUTPUT", f"{label}: inconsistent test failure")
            receipt["failed_tests"] = sorted(failures)
            require(failures, "MUT-MISSED", f"{label}: typed replacement survived")
            require(control.test in failures, "MUT-MISSED", f"{label}: registered integration test did not fail")
            site = assertion_site(failures[control.test], control.test, self.report["crate"],
                                  self.workspace, self.snapshot)
            require(site, "MUT-RUNNER", f"{label}: registered test failed without an external assertion")
            self.verify_witness_command(folder, "test", artifact, executable_digest,
                                        control.test.split("$", 1)[1], label)
            receipt["witness_executable"] = {"path": artifact["executable"], "sha256": executable_digest}
            self.verify_assertion(folder, label, receipt, expected, baseline_tests, control.test,
                                  site, failures[control.test], artifact)
            receipt["assertion"] = site.location
            receipt["status"] = "caught"
        except (Refusal, OSError, UnicodeError) as error:
            receipt.update(status="refused", code=getattr(error, "code", "MUT-SETUP"), detail=str(error))
            raise
        finally:
            try:
                # This is the private copy, and the file is the only intended edit.
                # Refuse an unexpected new path before restoring the saved bytes.
                require(path.resolve() == path and path.is_file() and path.stat().st_nlink == 1,
                        "MUT-SETUP", f"{label}: scratch source path changed")
                path.write_bytes(saved)
                require(path.read_bytes() == saved, "MUT-SETUP", f"{label}: scratch source restoration failed")
                if receipt["status"] == "caught":
                    self.check_copy(self.snapshot)
            except (OSError, Refusal) as error:
                receipt.update(status="refused", code=getattr(error, "code", "MUT-SETUP"), detail=str(error))
                raise
            finally:
                self.write_receipt(folder, receipt)
        return True

    def restored_baseline(self, tests):
        """Verify source restoration and rerun the full untouched test set."""
        folder = self.output.parent / "restored"
        folder.mkdir()
        receipt = {"status": "pending", "evidence_dir": folder.name}
        try:
            self.check_copy(self.snapshot)
            build = self.phase(self.build_args, folder, "build", BUILD_SECONDS, receipt)
            require(build == 0, "MUT-BASELINE", "restored baseline did not build")
            self.require_built(folder, "restored baseline")
            self.check_copy(self.snapshot)
            status = self.phase(self.run_args, folder, "test", TEST_SECONDS, receipt)
            require(status == 0, "MUT-BASELINE", "restored baseline did not pass")
            ran, failures = self.test_results(folder, "restored baseline")
            require(not failures and ran == tests, "MUT-BASELINE", "restored baseline test set changed")
            self.check_copy(self.snapshot)
            if self.assertion_env is not None:
                built = self.phase(self.build_args, folder, "assertion-build", BUILD_SECONDS,
                                   receipt, env=self.assertion_env)
                require(built == 0, "MUT-BASELINE", "restored assertion provenance build failed")
                self.require_built(folder, "restored baseline", "assertion-build")
                self.check_copy(self.snapshot)
                status = self.phase(self.run_args, folder, "assertion-test", TEST_SECONDS,
                                    receipt, env=self.assertion_env)
                require(status == 0, "MUT-BASELINE", "restored assertion provenance tests failed")
                ran, failures = self.test_results(folder, "restored baseline", "assertion-test")
                require(not failures and ran == tests, "MUT-BASELINE",
                        "restored assertion provenance test set changed")
                self.check_copy(self.snapshot)
            receipt.update(status="passed", tests=len(ran))
        except Refusal as error:
            receipt.update(status="refused", code=error.code, detail=str(error))
            raise
        finally:
            self.write_receipt(folder, receipt)
            self.report["restored_baseline"] = receipt
