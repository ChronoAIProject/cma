"""Unit tests and live process-watchdog tests for mutations.py."""
import io
import json
import os
import shlex
import signal
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from types import SimpleNamespace
from unittest.mock import patch

import mutations
from mutation_paths import Package, workspace_packages
from proof_pipeline import Session
from refusals import Refusal


PACKAGE = "sample"
FILE = "crates/sample/src/lib.rs"
MUTANT = {
    "name": FILE + ":2:7: replace >= with < in fits",
    "file": FILE, "package": PACKAGE, "genre": "BinaryOperator", "replacement": "<",
    "function": {
        "function_name": "fits", "return_type": "-> bool",
        "span": {"start": {"line": 1, "column": 1}, "end": {"line": 3, "column": 2}},
    },
    "span": {"start": {"line": 2, "column": 7}, "end": {"line": 2, "column": 9}},
}
SOURCE = "pub fn fits(n: u8) -> bool {\n    n >= 10\n}\n"


def function(text=SOURCE, start=1, end=3, filename="lib.rs"):
    return SimpleNamespace(file=filename, start=start, end=end, body=start,
                           text=text.rstrip("\n"), expansion="")


def inventory(**functions):
    return SimpleNamespace(functions=functions)


def phase(name, status):
    args = ["cargo", "nextest", "run", "--locked"]
    if name == "Build":
        args += ["--no-run"]
    return dict(phase=name, duration=0.1, process_status=status, argv=args)


def test_events(result="ok", name="transition"):
    suite = {"type": "suite", "nextest": {"crate": PACKAGE, "test_binary": "boundary", "kind": "test"}}
    test = {"type": "test", "name": f"{PACKAGE}::boundary${name}"}
    failed = int(result == "failed")
    events = [
        dict(suite, event="started", test_count=1),
        dict(test, event="started"),
        dict(test, event=result, **({"stdout": "test result: FAILED. 0 passed; 1 failed;"} if failed else {})),
        dict(suite, event=result, passed=1 - failed, failed=failed, ignored=0, measured=0, filtered_out=0),
    ]
    return "\n".join(json.dumps(event) for event in events)


class RefusalTests(unittest.TestCase):
    def assert_refusal(self, code, call, *args):
        with self.assertRaises(Refusal) as error:
            call(*args)
        self.assertEqual(error.exception.code, code)
        return error.exception


class SelectionTests(RefusalTests):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        self.crate = self.root / "api/crates/sample"
        self.base = self.root / "base"
        self.package = Package(self.root / "api", PACKAGE, Path("crates/sample"), ())
        self.previous = Package(self.root, PACKAGE, Path("base"), ())
        for crate in (self.crate, self.base):
            (crate / "src").mkdir(parents=True)
        (self.crate / "src/lib.rs").write_text(SOURCE)
        self.old = SOURCE.replace(">=", ">")
        (self.base / "src/lib.rs").write_text(self.old)
        self.candidate = inventory(fits=function())
        self.original = inventory(fits=function(self.old))

    def test_diff_uses_the_workspace_path_and_includes_additions_and_deletions(self):
        (self.crate / "src/added.rs").write_text("fn added() {}")
        (self.base / "src/gone.rs").write_text("fn gone() {}\n")
        with patch.object(mutations, "campaign") as campaign, redirect_stdout(io.StringIO()):
            mutations.selected(self.package, self.previous, self.candidate, self.original)
        diff = campaign.call_args.args[1]
        self.assertIn("+++ b/crates/sample/src/lib.rs\n", diff)
        self.assertIn("+    n >= 10\n", diff)
        self.assertIn("--- /dev/null\n+++ b/crates/sample/src/added.rs\n", diff)
        self.assertIn("+fn added() {}\n", diff)
        self.assertIn("--- a/crates/sample/src/gone.rs\n+++ /dev/null\n", diff)
        self.assertNotIn(str(self.root), diff)

    def test_replay_silences_cargo_progress_but_keeps_compiler_and_test_events(self):
        api = self.package.workspace
        (api / "Cargo.toml").write_text("[workspace]\n")
        (api / "Cargo.lock").write_text("version = 4\n")
        (self.crate / "Cargo.toml").write_text(f'[package]\nname = "{PACKAGE}"\n')
        events = {
            "mutants-version": f"cargo-mutants {mutations.VERSION}",
            "nextest-version": f"cargo-nextest {mutations.NEXTEST_VERSION} (fixture)",
            "list": json.dumps([MUTANT]),
        }

        def capture(command, cwd, env, folder, label, deadline, **kwargs):
            if label != "execution":
                return 0, events[label]
            self.assertIn("--cargo-arg=--cargo-quiet", command)
            self.assertIn("--cargo-arg=--cargo-message-format=json", command)
            self.assertIn("--cargo-test-arg=--message-format=libtest-json-plus", command)
            self.assertIn("--cargo-test-arg=--status-level=all", command)
            self.assertNotIn("--cargo-arg=--quiet", command)
            raise Refusal("MUT-RUNNER", "captured before execution")

        with patch.object(mutations, "command_output", side_effect=capture), \
                patch.object(mutations, "read_controls", return_value=("{}", {})), \
                patch.dict(os.environ, {"CMA_MUTATION_EVIDENCE_DIR": str(self.root / "evidence")}):
            functions = self.candidate.functions
            report = mutations.evidence(self.package, "acceptance")
            error = self.assert_refusal("MUT-RUNNER", mutations.campaign,
                                        self.package, None, functions, functions, report, 30)
            self.assertEqual(str(error), "captured before execution")

    def test_unchanged_library_does_not_launch_cargo(self):
        (self.base / "src/lib.rs").write_text(SOURCE)
        with patch.object(mutations, "campaign") as campaign, redirect_stdout(io.StringIO()):
            report = mutations.selected(self.package, self.previous, self.candidate, self.candidate)
        campaign.assert_not_called()
        self.assertEqual(report["status"], "no_changed_bodies")

    def test_stale_inventory_fails_before_cargo(self):
        with patch.object(mutations, "campaign") as campaign, redirect_stdout(io.StringIO()):
            error = self.assert_refusal("MUT-SETUP", mutations.selected,
                                        self.package, self.previous, self.original, self.original)
        campaign.assert_not_called()
        self.assertEqual(error.fields["mutation_report"]["status"], "refused")

    def test_inventory_cannot_credit_a_different_source_path_with_identical_text(self):
        elsewhere = function()
        elsewhere.path = "tests/lib.rs"
        with patch.object(mutations, "campaign") as campaign, redirect_stdout(io.StringIO()):
            self.assert_refusal("MUT-SETUP", mutations.selected, self.package, self.previous,
                                inventory(fits=elsewhere), self.original)
        campaign.assert_not_called()

    def test_non_body_rust_edit_requires_coverage(self):
        self.base.joinpath("src/lib.rs").write_text(SOURCE)
        self.crate.joinpath("src/constants.rs").write_text("const LIMIT: u8 = 9;\n")
        with patch.object(mutations, "campaign") as campaign, redirect_stdout(io.StringIO()):
            error = self.assert_refusal("MUT-ZERO-SELECTED", mutations.selected,
                                        self.package, self.previous, self.candidate, self.candidate)
        campaign.assert_not_called()
        self.assertEqual(error.fields["mutation_report"]["changed_files"], ["src/constants.rs"])

    def test_spec_only_edit_needs_no_mutation_campaign(self):
        self.base.joinpath("src/lib.rs").write_text(SOURCE)
        self.base.joinpath("src/rule_spec.rs").write_text("old")
        self.crate.joinpath("src/rule_spec.rs").write_text("new")
        self.candidate.specs = {"rule": SimpleNamespace(file="rule_spec.rs")}
        with patch.object(mutations, "campaign") as campaign, redirect_stdout(io.StringIO()):
            report = mutations.selected(self.package, self.previous, self.candidate, self.candidate)
        campaign.assert_not_called()
        self.assertEqual(report["status"], "no_changed_bodies")

    def test_new_skip_marker_fails_even_with_unchanged_function_text(self):
        (self.crate / "src/lib.rs").write_text("#[cfg_attr(test, mutants::skip)]\n" + self.old)
        self.candidate = inventory(fits=function(self.old, start=2, end=4))
        with patch.object(mutations, "campaign") as campaign, redirect_stdout(io.StringIO()):
            error = self.assert_refusal("MUT-STATIC", mutations.selected,
                                        self.package, self.previous, self.candidate, self.original)
        campaign.assert_not_called()
        self.assertEqual(error.fields["mutation_report"]["static_findings"][0]["line"], 1)

    def test_other_function_cannot_cover_an_unmatched_change(self):
        functions = dict(self.candidate.functions, unrelated=function(filename="other.rs"))
        report = mutations.evidence(self.package, "changed")
        mutations.collect_scope(report, {MUTANT["name"]: MUTANT}, functions, functions, self.package)
        self.assertEqual(report["matched_functions"], ["fits"])
        self.assertEqual(report["unmatched_functions"], ["unrelated"])

    def test_dangerous_candidate_stays_in_the_report(self):
        name = FILE + ":2:7: replace += with *= in fits"
        item = dict(MUTANT, name=name, replacement="*=")
        report = mutations.evidence(self.package, "changed")
        functions = self.candidate.functions
        mutations.collect_scope(report, {name: item}, functions, functions, self.package)
        self.assertEqual(report["quarantined_mutants"], [name])
        self.assertEqual(report["mutants"][0]["status"], "quarantined")

    def test_match_accepts_a_syn_span_starting_on_an_attribute(self):
        report = mutations.evidence(self.package, "changed")
        functions = {"fits": function(start=2)}
        mutations.collect_scope(report, {MUTANT["name"]: MUTANT}, functions, functions, self.package)
        self.assertEqual(report["matched_functions"], ["fits"])

    def test_scope_ties_do_not_credit_any_function(self):
        report = mutations.evidence(self.package, "changed")
        functions = {"one::fits": function(), "two::fits": function()}
        mutations.collect_scope(report, {MUTANT["name"]: MUTANT}, functions, functions, self.package)
        self.assertEqual(report["unmatched_functions"], ["one::fits", "two::fits"])
        self.assertEqual(report["unmapped_mutants"], [MUTANT["name"]])


class NestedSelectionTests(RefusalTests):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        self.api = self.root / "api"
        self.parent = Path("crates/outer")
        self.child = self.parent / "src/components/leaf-dir"
        self.neighbor = self.child.with_name("leaf-dir-extra")
        self.members = {
            name: {"name": name, "manifest_path": str(self.api / rel / "Cargo.toml")}
            for name, rel in (("outer", self.parent), ("inner-name", self.child))
        }
        self.packages = workspace_packages(self.api, self.members)
        for directory in (self.parent, self.child, self.neighbor):
            source = self.api / directory / "src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text(SOURCE)

    def test_session_uses_current_manifest_path_and_base_package_identity(self):
        previous_tree = self.root / "previous"
        old_crate = previous_tree / "api/crates/former-dir"
        (old_crate / "src").mkdir(parents=True)
        old = SOURCE.replace(">=", ">")
        (old_crate / "src/lib.rs").write_text(old)
        session = Session(SimpleNamespace(api=self.api), self.members,
                          SimpleNamespace(), "comparison")
        self.addCleanup(session.close)
        session.previous_tree = previous_tree
        session.old_members = {
            "inner-name": {"name": "inner-name", "manifest_path": str(old_crate / "Cargo.toml")}
        }
        session.prepared = {"inner-name": SimpleNamespace(
            inventory=inventory(fits=function()), original=inventory(fits=function(old)),
        )}
        with patch.object(mutations, "campaign") as campaign, redirect_stdout(io.StringIO()):
            report = session.mutation()["crates"]["inner-name"]
        self.assertEqual(report["crate"], "inner-name")
        self.assertEqual(report["changed_functions"], ["fits"])
        package, diff, *_ = campaign.call_args.args
        self.assertEqual(package, self.packages["inner-name"])
        path = f"{self.child}/src/lib.rs"
        self.assertEqual(diff.splitlines()[:2], [f"--- a/{path}", f"+++ b/{path}"])
        self.assertNotIn("former-dir", diff)

    def test_child_source_and_inventory_do_not_count_for_parent(self):
        outer = self.packages["outer"]
        child_path = f"{self.child.relative_to(self.parent)}/src/lib.rs"
        neighbor_path = f"{self.neighbor.relative_to(self.parent)}/src/lib.rs"
        self.assertEqual(set(mutations.source_files(outer)), {"src/lib.rs", neighbor_path})
        self.assertEqual(set(mutations.source_files(self.packages["inner-name"])), {"src/lib.rs"})
        self.assertIn(self.api / self.child / "src/lib.rs", mutations.package_inputs(outer))
        foreign = inventory(fits=function(filename=child_path.removeprefix("src/")))
        with patch.object(mutations, "campaign") as campaign:
            self.assert_refusal("MUT-SETUP", mutations.checked, outer, "acceptance", foreign)
        campaign.assert_not_called()
        file = f"{self.child}/src/lib.rs"
        name = MUTANT["name"].replace(FILE, file)
        report = mutations.evidence(outer, "acceptance")
        mutations.collect_scope(report, {name: dict(MUTANT, file=file, name=name, package="outer")},
                                foreign.functions, foreign.functions, outer)
        self.assertEqual(report["unmatched_functions"], ["fits"])
        self.assertEqual(report["unmapped_mutants"], [name])

    def test_candidate_requires_exact_package_and_owned_workspace_path(self):
        package = self.packages["inner-name"]
        path = f"{self.child}/src/lib.rs"

        def candidate(file, name=package.name):
            return dict(MUTANT, file=file, package=name, name=f"{file}:2:7: replace >= with < in fits")

        good = candidate(path)
        expected = mutations.candidate_map([good], package)
        report = mutations.evidence(package, "changed")
        functions = {"fits": function()}
        mutations.collect_scope(report, expected, functions, functions, package)
        self.assertEqual(report["matched_functions"], ["fits"])
        self.assert_refusal("MUT-OUTPUT", mutations.candidate_map, [good, good], package)
        (self.api / self.child / "src/link.rs").symlink_to(self.api / self.parent / "src/lib.rs")
        for file, name in (
            (path, "leaf-dir"),
            (f"{self.neighbor}/src/lib.rs", package.name),
            (f"{self.child}/src/../src/lib.rs", package.name),
            (f"{self.child}/src/link.rs", package.name),
        ):
            with self.subTest(file=file, name=name):
                self.assert_refusal("MUT-OUTPUT", mutations.candidate_map, [candidate(file, name)], package)
        self.assert_refusal("MUT-OUTPUT", mutations.candidate_map, [candidate(path, "outer")],
                            self.packages["outer"])

    def test_outside_and_duplicate_manifest_directories_refuse(self):
        for manifest in (self.root / "outside/Cargo.toml", self.api / self.parent / "Cargo.toml"):
            members = dict(self.members, other={"name": "other", "manifest_path": str(manifest)})
            with self.subTest(manifest=manifest):
                self.assert_refusal("MUT-SETUP", workspace_packages, self.api, members)


class OutputTests(RefusalTests):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        (self.root / "log").mkdir()
        self.package = Package(self.root / "api", PACKAGE, Path("crates/sample"), ())
        self.report = mutations.evidence(self.package, "changed")
        self.expected = {MUTANT["name"]: MUTANT}
        functions = {"fits": function()}
        mutations.collect_scope(self.report, self.expected, functions, functions, self.package)
        self.baseline = dict(scenario="Baseline", summary="Success", log_path="log/baseline",
                             phase_results=[phase("Build", "Success"), phase("Test", "Success")])
        self.outcome = dict(scenario={"Mutant": MUTANT}, summary="CaughtMutant", log_path="log/mutant",
                            phase_results=[phase("Build", "Success"), phase("Test", {"Failure": 100})])
        (self.root / "log/baseline").write_text(test_events())
        (self.root / "log/mutant").write_text(test_events("failed"))
        (self.root / "mutants.json").write_text(json.dumps([MUTANT]))
        self.data = dict(cargo_mutants_version=mutations.VERSION, start_time="start", end_time="end",
                         total_mutants=1, caught=1, missed=0, unviable=0, timeout=0, success=0,
                         outcomes=[self.baseline, self.outcome])

    def check_run(self, status=0):
        (self.root / "outcomes.json").write_text(json.dumps(self.data))
        mutations.check_run(self.root, self.expected, self.report, status, self.package)

    def test_complete_catch(self):
        self.check_run()
        self.assertEqual(self.report["caught"], 1)
        self.assertEqual(self.report["baseline"]["tests"], 1)

    def test_missed_candidate_never_passes(self):
        self.outcome["summary"] = "MissedMutant"
        self.outcome["phase_results"][-1]["process_status"] = "Success"
        (self.root / "log/mutant").write_text(test_events())
        self.data.update(caught=0, missed=1)
        self.assert_refusal("MUT-MISSED", self.check_run, 2)
        self.assertEqual(self.report["missed"], 1)

    def test_duplicate_and_omitted_outcomes_fail(self):
        self.data["outcomes"] = [self.baseline]
        self.assert_refusal("MUT-OUTPUT", self.check_run)
        self.data["outcomes"] = [self.baseline, self.outcome, self.outcome]
        self.assert_refusal("MUT-OUTPUT", self.check_run)

    def test_invalid_json_and_candidate_span_fail(self):
        for payload in ('', 'garbage', '{"x": 1', '{"x": 1, "x": 2}', r'{"x": 1, "\u0078": 2}',
                        '[NaN]', '[Infinity]', '[-Infinity]', '[1e400]', '[-1e400]',
                        r'"\ud800"', "5" * 5000):
            with self.subTest(payload=payload[:40]):
                self.assert_refusal("MUT-OUTPUT", mutations.load_json, payload, "list")
        bad = dict(MUTANT, span={"start": {"line": 2, "column": 5}, "end": {"line": 1, "column": 5}})
        for value in ([bad], [MUTANT, MUTANT], [{}], {"items": []}):
            self.assert_refusal("MUT-OUTPUT", mutations.candidate_map, value, self.package)

    def test_oversized_integer_duration_fails_as_invalid_output(self):
        self.outcome["phase_results"][0]["duration"] = 10**400
        self.assert_refusal("MUT-OUTPUT", self.check_run)

    def test_log_keeps_lf_framing_and_refuses_bare_cr_or_bad_utf8(self):
        failed = test_events("failed")
        (self.root / "log/mutant").write_bytes(failed.replace("\n", "\r\n").encode("utf-8"))
        self.check_run()
        self.assertEqual(self.report["caught"], 1)
        lines = failed.split("\n")
        injected = "\n".join([lines[0], lines[1], "noise\r" + lines[2], lines[3]]).encode("utf-8")
        for raw in (
            failed.replace("\n", "\r").encode("utf-8"),
            injected,
            failed.encode("utf-8") + b"\n\xff\n",
            failed.replace("transition", r"transition\ud800").encode("utf-8"),
        ):
            with self.subTest(raw=raw[:40]):
                (self.root / "log/mutant").write_bytes(raw)
                self.assert_refusal("MUT-OUTPUT", self.check_run)

    def test_command_output_checks_status_before_decoding_stdout(self):
        def direct_guard(command, cwd, env, stdout, stderr, label, seconds):
            return subprocess.run(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                  stdout=stdout, stderr=stderr, timeout=10).returncode

        out = self.root / "cmd"
        out.mkdir()
        script = "import sys; sys.stdout.buffer.write(b'\\xff\\xc2'); sys.exit(int(sys.argv[1]))"
        with patch.object(mutations, "guarded", side_effect=direct_guard):
            with self.subTest(case="direct-fail"):
                status, text = mutations.command_output(
                    [sys.executable, "-B", "-c", script, "70"], out, os.environ, out, "fail", 9e18)
                self.assertEqual((status, text), (70, ""))
            with self.subTest(case="direct-ok-bad-utf8"):
                self.assert_refusal("MUT-OUTPUT", mutations.command_output,
                                    [sys.executable, "-B", "-c", script, "0"], out, os.environ, out, "ok", 9e18)
            with self.subTest(case="direct-discard"):
                status, text = mutations.command_output(
                    [sys.executable, "-B", "-c", script, "0"], out, os.environ, out, "discard", 9e18, read=False)
                self.assertEqual((status, text), (0, ""))

        api = self.root / "api"
        crate = api / "crates" / PACKAGE
        (crate / "src").mkdir(parents=True)
        (api / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
        (api / "Cargo.lock").write_text("version = 4\n", encoding="utf-8")
        (crate / "Cargo.toml").write_text(f'[package]\nname = "{PACKAGE}"\n', encoding="utf-8")
        (crate / "src/lib.rs").write_text(SOURCE, encoding="utf-8")
        body = self.root / "fake-cargo.py"
        body.write_text(
            "import json, os, sys\nfrom pathlib import Path\n"
            "mode, args = os.environ['MUT_STUB_MODE'], sys.argv[1:]\n"
            "if args == ['mutants', '--version']:\n"
            "    if mode == 'mutants-ver': sys.stdout.buffer.write(b'\\xff'); sys.exit(1)\n"
            f"    print('cargo-mutants {mutations.VERSION}'); sys.exit(0)\n"
            "if args == ['nextest', '--version']:\n"
            "    if mode == 'nextest-ver': sys.stdout.buffer.write(b'\\xff'); sys.exit(1)\n"
            f"    print('cargo-nextest {mutations.NEXTEST_VERSION} (stub)'); sys.exit(0)\n"
            "if '--list' in args:\n"
            "    if mode == 'list-fail': sys.stdout.buffer.write(b'\\xff'); sys.exit(1)\n"
            f"    sys.stdout.write({json.dumps(json.dumps([MUTANT]))}); sys.exit(0)\n"
            "out = Path(args[args.index('--output') + 1]) / 'mutants.out'\n"
            "(out / 'log').mkdir(parents=True, exist_ok=True)\n"
            "sys.stdout.buffer.write(b'diag \\xff\\n')\n"
            "if mode == 'exec-fail': sys.exit(70)\n"
            f"(out / 'mutants.json').write_text({json.dumps(json.dumps([MUTANT]))}, encoding='utf-8')\n"
            f"(out / 'log/baseline').write_text({json.dumps(test_events())}, encoding='utf-8')\n"
            f"(out / 'log/mutant').write_text({json.dumps(test_events('failed'))}, encoding='utf-8')\n"
            f"(out / 'outcomes.json').write_text({json.dumps(json.dumps(self.data))}, encoding='utf-8')\n",
            encoding="utf-8",
        )
        stub = self.root / "fake-cargo"
        stub.write_text(f'#!/bin/sh\nexec {shlex.quote(sys.executable)} -B {shlex.quote(str(body))} "$@"\n',
                        encoding="utf-8")
        stub.chmod(0o755)
        functions = {"fits": function()}
        with patch.object(mutations, "guarded", side_effect=direct_guard):
            for mode, code in (
                ("mutants-ver", "MUT-PIN"),
                ("nextest-ver", "MUT-PIN"),
                ("list-fail", "MUT-RUNNER"),
                ("exec-fail", "MUT-RUNNER"),
                ("exec-ok", None),
            ):
                with self.subTest(mode=mode), patch.dict(os.environ, {"CARGO": str(stub), "MUT_STUB_MODE": mode}):
                    report = mutations.evidence(self.package, "acceptance")
                    if code is None:
                        mutations.campaign(self.package, None, functions, functions, report, 30)
                        self.assertEqual(report["caught"], 1)
                    else:
                        self.assert_refusal(code, mutations.campaign, self.package, None, functions, functions, report, 30)

    def test_report_cannot_claim_a_catch_after_an_aborted_or_skipped_run(self):
        for log, code in [
            ("SIGKILL [0s] (1/1) sample::boundary transition", "MUT-RESOURCE"),
            ("TIMEOUT [10s] (1/1) sample::boundary transition", "MUT-TIMEOUT"),
            ("ABORT [0s] (1/1) sample::boundary transition", "MUT-RUNNER"),
            (test_events("failed").replace("test result: FAILED.", "aborted"), "MUT-RUNNER"),
            (test_events("failed", name="different"), "MUT-RUNNER"),
            ("", "MUT-OUTPUT"),
        ]:
            with self.subTest(code=code, log=log[:20]):
                (self.root / "log/mutant").write_text(log)
                self.assert_refusal(code, self.check_run)

    def test_nextest_diagnostics_cannot_supply_replay_test_events(self):
        with self.assertRaises(Refusal) as error:
            mutations.test_output("", "replay", PACKAGE, diagnostics=test_events("failed"))
        self.assertEqual(error.exception.code, "MUT-OUTPUT")
        with self.assertRaises(Refusal) as error:
            mutations.test_output(test_events("failed"), "replay", PACKAGE, diagnostics="TIMEOUT [10s]")
        self.assertEqual(error.exception.code, "MUT-TIMEOUT")

    def test_process_failure_never_counts_as_a_catch(self):
        for status, code in [
            ("Timeout", "MUT-TIMEOUT"), ({"Signalled": 9}, "MUT-RESOURCE"),
            ({"Failure": 101}, "MUT-BUILD"), ({"Failure": 4}, "MUT-RUNNER"),
            ({"Failure": 105}, "MUT-RUNNER"), ("Other", "MUT-RUNNER"),
        ]:
            with self.subTest(status=status):
                self.outcome["phase_results"][-1]["process_status"] = status
                self.assert_refusal(code, self.check_run)
        self.outcome["phase_results"] = [phase("Build", {"Failure": 101})]
        self.outcome["summary"] = "Unviable"
        self.assert_refusal("MUT-BUILD", self.check_run)

    def test_wrong_version_counters_or_exit_refuse(self):
        self.data["cargo_mutants_version"] = "0.0.0"
        self.assert_refusal("MUT-OUTPUT", self.check_run)
        self.data["cargo_mutants_version"] = mutations.VERSION
        self.data["caught"] = 2
        self.assert_refusal("MUT-OUTPUT", self.check_run)
        self.data["caught"] = 1
        self.assert_refusal("MUT-OUTPUT", self.check_run, 2)
        self.assert_refusal("MUT-RUNNER", self.check_run, 70)


@unittest.skipUnless(sys.platform in ("darwin", "linux"), "needs Darwin or Linux process accounting")
class WatchdogTests(RefusalTests):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.pid_file = self.root / "pids"

    def run_guard(self, script, seconds=3, limit=2 * 1024 * 1024):
        return mutations.guarded([sys.executable, "-c", script], self.root, os.environ,
                                 subprocess.DEVNULL, subprocess.DEVNULL, "watchdog test", seconds, limit)

    def assert_children_stopped(self):
        child, group, session = map(int, self.pid_file.read_text().split())
        self.assertEqual(child, group)
        self.assertNotEqual(child, session)
        row = mutations.process_table().get(child)
        self.assertTrue(row is None or row[3].startswith("Z"), row)

    def child_script(self, work, wait=True):
        grandchild = (
            "import os, signal, time; os.setpgid(0, 0); "
            "signal.signal(signal.SIGTERM, signal.SIG_IGN); "
            f"open({str(self.pid_file)!r}, 'w').write(f'{{os.getpid()}} {{os.getpgrp()}} {{os.getsid(0)}}'); "
            + work
        )
        parent = f"import pathlib, subprocess, sys, time; p = subprocess.Popen([sys.executable, '-c', {grandchild!r}]); "
        if wait:
            return parent + "p.wait()"
        return parent + f"f = pathlib.Path({str(self.pid_file)!r});\nwhile not f.exists(): time.sleep(0.01)"

    def test_test_process_in_other_group_is_capped_by_memory(self):
        script = self.child_script("memory = bytearray(96 * 1024 * 1024); time.sleep(9)")
        self.assert_refusal("MUT-RESOURCE", self.run_guard, script, 5, 48 * 1024)
        self.assert_children_stopped()

    def test_deadline_kills_a_descendant_that_ignores_sigterm(self):
        script = self.child_script("time.sleep(9)")
        self.assert_refusal("MUT-TIMEOUT", self.run_guard, script, 1)
        self.assert_children_stopped()

    def test_detached_process_group_cannot_leak_after_parent_exit(self):
        script = self.child_script("time.sleep(9)", wait=False)
        self.assert_refusal("MUT-RUNNER", self.run_guard, script)
        self.assert_children_stopped()

    def test_sigterm_to_supervisor_stops_its_descendants(self):
        # Exercise the user's cancellation path without sending a signal to
        # the unittest process itself.
        import time
        script = self.child_script("time.sleep(9)")
        guard = (
            "import os, subprocess, sys; from pathlib import Path; import mutations; "
            "from refusals import Refusal;\n"
            "try:\n"
            f" mutations.guarded([sys.executable, '-c', {script!r}], Path.cwd(),"
            " os.environ, subprocess.DEVNULL, subprocess.DEVNULL, 'cancel', 8)\n"
            "except Refusal as err:\n"
            " print(err.code, err); sys.exit(7)\n"
        )
        env = dict(os.environ, PYTHONPATH=str(Path(mutations.__file__).parent))
        child = subprocess.Popen([sys.executable, "-B", "-c", guard], stdout=subprocess.PIPE,
                                 stderr=subprocess.PIPE, env=env, text=True)
        try:
            deadline = time.monotonic() + 3
            while not self.pid_file.exists() and child.poll() is None and time.monotonic() < deadline:
                time.sleep(0.02)
            if not self.pid_file.exists():
                if child.poll() is None:
                    child.terminate()
                _, stderr = child.communicate(timeout=4)
                self.fail(f"Mutation supervisor did not start its test child: {stderr}")
            child.send_signal(signal.SIGTERM)
            stdout, stderr = child.communicate(timeout=4)
            self.assertEqual(child.returncode, 7, stderr)
            self.assertIn("MUT-RUNNER cancel: received SIGTERM", stdout)
            self.assert_children_stopped()
        finally:
            if child.poll() is None:
                child.terminate()
                child.communicate(timeout=4)

    def test_watchdog_allows_a_bounded_process(self):
        self.assertEqual(self.run_guard("print('ok')"), 0)

    def test_cannot_start_without_accounting(self):
        with patch.object(mutations, "process_table", side_effect=OSError), patch.object(subprocess, "Popen") as spawn:
            self.assert_refusal("MUT-WATCHDOG", self.run_guard, "print('unreachable')")
        spawn.assert_not_called()


if __name__ == "__main__":
    unittest.main()
