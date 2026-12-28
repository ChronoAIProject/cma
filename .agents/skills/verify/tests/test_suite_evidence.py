"""Test the execution records for registered Cargo integration suites."""

from contextlib import redirect_stderr
from io import StringIO
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from context import Checkout
from nextest_evidence import ListOrRun, executed
import registered_checks
from registered_checks import catalog, run_cases, selected
from refusals import Refusal
from scope import Selection


def inventory_receipt(binary, cases):
    package = binary["crate"]
    target = binary["test_binary"]
    identity = f"{package}::{target}"
    return json.dumps({
        "test-count": len(cases),
        "rust-suites": {
            identity: {"binary-id": identity, "package-name": package, "binary-name": target,
                       "kind": "test", "status": "listed", "testcases": cases},
        },
    }).encode("utf-8")


class SuiteEvidence(unittest.TestCase):
    def check_receipt(self, features=None, omit_control=False, output_text=""):
        suite = {"id": "ordering", "package": "counter", "target": "revisions",
                 "tests": ["writers"], "controls": ["lost_update"]}
        if features is not None:
            suite["features"] = features

        def run(*args, **kwargs):
            self.assertEqual(args[2:7], ("--locked", "-p", "counter", "--test", "revisions"))
            self.assertIn("--ignore-default-filter", args)
            self.assertNotIn("--all-features", args)
            requested = args[args.index("--features") + 1].split(",") if "--features" in args else []
            self.assertEqual(requested, features or [])
            binary = {"crate": "counter", "test_binary": "revisions", "kind": "test"}
            if args[1] == "list":
                cases = {name: {"kind": "test", "ignored": False} for name in ("writers", "lost_update")}
                return SimpleNamespace(returncode=0, stdout=inventory_receipt(binary, cases), stderr=b"")
            self.assertEqual(args[:2], ("nextest", "run"))
            self.assertEqual(args[args.index("--retries") + 1], "0")
            self.assertIn("--no-tests=fail", args)
            names = ["writers"] if omit_control else ["writers", "lost_update"]
            rows = [{"type": "suite", "event": "started", "test_count": len(names), "nextest": binary}]
            for name in names:
                for event in ("started", "ok"):
                    rows.append({"type": "test", "event": event, "name": "counter::revisions$" + name,
                                 "exec_time": 0.1, "stdout": output_text})
            rows.append({"type": "suite", "event": "ok", "passed": len(names),
                         "failed": 0, "ignored": 0, "measured": 0, "filtered_out": 0, "exec_time": 1, "nextest": binary})
            output = "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows)
            return SimpleNamespace(returncode=0, stdout=output.encode("utf-8"), stderr=b"")

        return run_cases(SimpleNamespace(cargo=run, environment=dict), suite)

    def test_receipt_preserves_explicit_feature_requests(self):
        for features in (None, [], ["model-locks"], ["model-locks", "queue"]):
            with self.subTest(features=features):
                receipt = self.check_receipt(features)
                self.assertEqual(receipt["features"], features or [])
                self.assertEqual(receipt["tests"], ["writers"])
                self.assertEqual(receipt["controls"], ["lost_update"])

    def test_missing_control_is_still_refused(self):
        with self.assertRaises(Refusal) as refused:
            self.check_receipt(["model-locks"], omit_control=True)
        self.assertEqual(refused.exception.code, "SUITE-FAILED")
        self.assertIn("[BOUNDARY-MISSING]", str(refused.exception))
        self.assertIn("lost_update", str(refused.exception))

    def test_unicode_inside_test_output_is_not_a_record_separator(self):
        receipt = self.check_receipt(output_text="one\u2028two\u2029three\u0085four")
        self.assertEqual(receipt["tests"], ["writers"])
        self.assertEqual(receipt["controls"], ["lost_update"])


class SuiteRegistration(unittest.TestCase):
    def read(self, duplicate=False, **changes):
        base = {"package": "counter", "owners": ["counter"], "target": "revisions",
                "tests": ["writers"], "controls": ["lost_update"], "features": ["model-locks"]}
        store = dict(base, id="storage", phase="agreement")
        search = dict(base, id="ordering", phase="exploration", storage=True, agreement=["storage"])
        rule = {"phase": "exploration", "owner": "counter", "rule": "Increasing", "checks": ["ordering"]}
        doc = {"schema": changes.pop("schema", 1), "checks": [search, store], "requirements": [rule]}
        rule.update(changes.pop("rule", {}))
        search.update(changes)
        with TemporaryDirectory() as directory:
            root = Path(directory)
            checkout = SimpleNamespace(root=root, skill=root / "skill", api=root / "api")
            package = {"manifest_path": str(root / "api/crates/counter/Cargo.toml"),
                       "targets": [{"name": "revisions", "kind": ["test"]},
                                   {"name": "counter", "kind": ["lib"]}],
                       "features": {"model-locks": []}}
            (checkout.api / "formal").mkdir(parents=True)
            content = json.dumps(doc)
            if duplicate:
                content = content[:-1] + ', "requirements": []}'
            (checkout.api / "formal/checks.json").write_text(content)
            return catalog(checkout, {"counter": package})

    def test_duplicate_json_keys_cannot_replace_a_rule(self):
        with self.assertRaises(Refusal) as refused:
            self.read(duplicate=True)
        self.assertEqual(refused.exception.code, "SUITE-OWNER")

    def test_required_agreement_must_have_the_right_phase(self):
        registered, rules = self.read()
        self.assertEqual(registered["ordering"]["agreement"], ["storage"])
        self.assertEqual(rules[0]["checks"], ["ordering"])
        for prerequisites in ([], ["unknown"], ["ordering"]):
            with self.subTest(prerequisites=prerequisites):
                with self.assertRaises(Refusal) as refused:
                    self.read(agreement=prerequisites)
                self.assertEqual(refused.exception.code, "SUITE-MISSING")

    def test_cargo_target_must_be_a_real_integration_target(self):
        for target in ("counter", "unknown"):
            with self.subTest(target=target):
                with self.assertRaises(Refusal) as refused:
                    self.read(target=target)
                self.assertEqual(refused.exception.code, "BOUNDARY-TARGET")

    def test_case_names_roles_features_and_types_are_checked(self):
        for changes in ({"features": ["unknown"]}, {"tests": []}, {"controls": []},
                        {"tests": ["writers", "writers"]}, {"controls": ["writers"]},
                        {"owners": ["counter", "counter"]}, {"features": ["model-locks", "model-locks"]},
                        {"storag": True}, {"rule": {"rule": " "}}, {"schema": True}, {"schema": 1.0}, {"storage": 0, "agreement": []},
                        {"rule": {"checks": "ordering"}}, {"rule": {"checks": ["ordering", "ordering"]}}):
            with self.subTest(changes=changes):
                with self.assertRaises(Refusal) as refused:
                    self.read(**changes)
                self.assertEqual(refused.exception.code, "SUITE-OWNER")


class ReceiptSegments(unittest.TestCase):
    start = {"type": "suite", "event": "started", "test_count": 2,
             "nextest": {"crate": "counter", "test_binary": "revisions", "kind": "test"}}
    done = {"type": "suite", "event": "ok", "passed": 1, "failed": 0, "ignored": 1,
            "measured": 0, "filtered_out": 0, "exec_time": 1, "nextest": start["nextest"]}
    visible = {"type": "test", "event": "started", "name": "counter::revisions$valid"}
    ignored = dict(visible, name="counter::revisions$ignored")
    passed = dict(visible, event="ok", exec_time=0.05)

    def read(self, rows):
        return executed("\n".join(map(json.dumps, rows)), "counter", "revisions")

    def test_segments_may_repeat_binary_counts_for_ignored_cases(self):
        first = [self.start, self.ignored, dict(self.done, passed=0)]
        last = [self.start, self.visible, self.passed, self.done]
        self.assertEqual(self.read(first + last), {"valid"})
        self.assertEqual(self.read(last + first), {"valid"})

    def test_inconsistent_records_are_refused(self):
        begin, end, start, ok, skip = self.start, self.done, self.visible, self.passed, self.ignored
        zero = dict(end, passed=0)
        rows = [begin, start, ok, skip, end]
        for records in (
            rows + [zero], rows + [begin], [begin] + rows, rows[1:], rows[:-1],
            [begin, start, start, ok, skip, end], [begin, start, ok, ok, skip, end],
            [begin, ok, start, skip, end], [begin, skip, end, begin, start, ok, zero],
            [begin, start, zero, begin, ok, skip, end], [begin, start, ok, end],
            rows + [begin, skip, zero], rows + [begin, zero], rows + [start],
            [begin, start, dict(ok, event="failed"), skip, end],
            [begin, dict(start, name="other::revisions$valid"), ok, skip, end],
            [dict(begin, test_count=3)] + rows[1:],
            *[rows[:-1] + [dict(end, **edit)] for edit in (
                {"event": "failed"}, {"passed": True}, {"failed": 1}, {"ignored": 0}, {"passed": 2})],
        ):
            with self.subTest(records=records):
                with self.assertRaises(Refusal) as refused:
                    self.read(records)
                self.assertEqual(refused.exception.code, "BOUNDARY-RECEIPT")

    def test_explicit_ignored_outcomes_cannot_also_pass(self):
        ignored = dict(self.ignored, event="ignored")
        wrong = dict(self.ignored, event="ok")
        rows = [self.start, self.ignored, self.visible, ignored, self.passed, self.done]
        self.assertEqual(self.read(rows), {"valid"})
        for events in ([ignored, ignored], [ignored, wrong], [wrong, ignored],
                       [dict(ignored, name="counter::revisions$unknown")]):
            with self.subTest(events=events):
                with self.assertRaises(Refusal) as refused:
                    self.read(rows[:3] + events + rows[4:])
                self.assertEqual(refused.exception.code, "BOUNDARY-RECEIPT")

    def test_only_complete_numeric_receipts_count(self):
        rows = [self.start, self.visible, self.passed, self.ignored, self.done]
        for index, field, invalid in (
            (2, "exec_time", (-1, True, None, "0.1", float("inf"))),
            (4, "exec_time", (-1, False, None, "1", float("nan"))),
            (4, "measured", (1, False, 0.0, -1, None)),
            (4, "filtered_out", (-1, "2", 3.1, True, None, 2**64)),
        ):
            for value in (*invalid, "missing"):
                edit = rows[index].copy()
                if value == "missing":
                    del edit[field]
                else:
                    edit[field] = value
                with self.subTest(index=index, field=field, value=value):
                    with self.assertRaises(Refusal) as problem:
                        self.read(rows[:index] + [edit] + rows[index+1:])
                    self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")

    def test_large_segment_specific_filter_counts_and_ignored_events(self):
        first = [self.start, self.ignored, dict(self.done, passed=0, filtered_out=2**64 - 1)]
        last = [self.start, self.visible, self.passed, self.done]
        self.assertEqual(self.read(first + last), {"valid"})
        skipped = dict(self.ignored, event="ignored")
        for events in (first[:2] + [skipped, first[2]] + last, first + last[:2] + [skipped] + last[2:]):
            with self.assertRaises(Refusal) as problem:
                self.read(events)
            self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")

    def test_non_json_constants_and_invalid_counts_are_receipt_errors(self):
        raw = "\n".join(map(json.dumps, [self.start, self.visible, self.passed, self.ignored, self.done]))
        for field in ('"ignored": 1, "x": NaN', '"ignored": 1, "x": -Infinity',
                      '"ignored": ' + "1" * 4400, '"ignored": 1, "x": "\\ud800"'):
            with self.assertRaises(Refusal) as problem:
                executed(raw.replace('"ignored": 1', field), "counter", "revisions")
            self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")
        for bad_exec in (str(10**400), "1e308", "1e400", "-1e400"):
            with self.subTest(exec_time=bad_exec[:20]):
                with self.assertRaises(Refusal) as problem:
                    executed(raw.replace('"exec_time": 0.05', f'"exec_time": {bad_exec}'), "counter", "revisions")
                self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")

    def test_receipt_fields_are_unambiguous(self):
        rows = [self.start, self.visible, self.passed, self.ignored, self.done]
        actual = "\n".join(map(json.dumps, rows))
        for invalid in (actual.replace('"passed": 1', '"passed": 0, "passed": 1'),
                        actual.replace('"event": "ok"', '"event": "failed", "event": "ok"', 1),
                        actual[:-1]):
            with self.subTest(invalid=invalid):
                with self.assertRaises(Refusal) as refused:
                    executed(invalid, "counter", "revisions")
                self.assertEqual(refused.exception.code, "BOUNDARY-RECEIPT")


class NextestReceipt(unittest.TestCase):
    list_receipt = json.dumps({
        "test-count": 3,
        "rust-suites": {
            "counter::revisions": {
                "binary-id": "counter::revisions", "package-name": "counter", "binary-name": "revisions",
                "kind": "test", "status": "listed",
                "testcases": {
                    "one": {"ignored": False, "kind": "test", "future-field": "café",
                            "filter-match": {"status": "mismatch", "reason": "expression"}},
                    "two": {"ignored": True, "kind": "test"},
                    "speed": {"ignored": False, "kind": "bench"},
                },
            },
        },
    }, ensure_ascii=False)

    def runner(self, output):
        cargo = Mock(return_value=SimpleNamespace(stdout=output.encode("utf-8"), stderr=b"", returncode=0))
        return ListOrRun(SimpleNamespace(cargo=cargo, environment=lambda: {"CARGO_TARGET_DIR": "target"}),
                         "counter", "revisions")

    def child_runner(self, stdout, stderr=b"", exit_code=0):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        cases = {"valid": {"kind": "test", "ignored": False}, "ignored": {"kind": "test", "ignored": True}}
        inventory = inventory_receipt(ReceiptSegments.start["nextest"], cases)
        script = ("import sys\n"
                  "if sys.argv[2] == 'list' and '--manifest-path' not in sys.argv:\n"
                  f"    sys.stdout.buffer.write({inventory!r})\n"
                  "else:\n"
                  f"    sys.stdout.buffer.write({stdout!r})\n"
                  f"    sys.stderr.buffer.write({stderr!r})\n"
                  f"    sys.exit({exit_code})\n")

        class ChildCheckout(Checkout):
            def cargo(self, *args, **kwargs):
                return self.command([sys.executable, "-I", "-B", "-c", script, *args],
                                    cwd=directory.name, **kwargs)

        return ListOrRun(ChildCheckout(Path(__file__).resolve().parents[1]), "counter", "revisions")

    def test_list_ignores_the_default_filter(self):
        runner = self.runner(self.list_receipt)
        runner.list("Cargo.toml", "base")
        self.assertIn("--ignore-default-filter", runner.checkout.cargo.call_args.args)

    def test_list_requires_unambiguous_case_inventory(self):
        good = self.list_receipt
        self.assertEqual(self.runner(good).list("Cargo.toml", "base"), {"one"})
        for output in (
            "", "[]", "{}", '{"rust-suites":{"other":1}}',
            good.replace('"counter::revisions":', '"other::revisions":'),
            good.replace('"binary-id": "counter::revisions"', '"binary-id": "counter::other"'),
            good.replace('"binary-id": "counter::revisions", ', ''),
            good.replace('"ignored": false', '"ignored": true, "ignored": false'),
            good.replace('"one":', '"one": {}, "one":'),
            good.replace('"two":', '"":'),
            good.replace('"ignored": false', '"ignored": 0'),
            good.replace('"kind": "bench"', '"kind": null'),
            good.replace('"test-count": 3', '"test-count": 4'),
            good.replace('"test-count": 3', '"test-count": NaN'),
            good.replace('"test-count": 3', '"test-count": Infinity'),
            good.replace('"test-count": 3', '"test-count": -Infinity'),
            good.replace('"test-count": 3', '"test-count": 1e400'),
            good.replace('"test-count": 3', '"test-count": -1e400'),
            good.replace('"test-count": 3', '"test-count": ' + "1" * 4400),
            good.replace('"café"', r'"\ud800"'),
            good.replace('"ignored": false', r'"\u0069gnored": true, "ignored": false'),
            "\ufeff" + good,
        ):
            with self.subTest(receipt=output[:100]):
                with self.assertRaises(Refusal) as problem:
                    self.runner(output).list("Cargo.toml", "base")
                self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")

    def test_partial_utf8_is_a_bad_receipt(self):
        for method, args in (("list", ("Cargo.toml", "base")), ("run", ({"one"},))):
            with self.subTest(method=method):
                runner = self.child_runner(b"\xc2")
                with self.assertRaises(Refusal) as problem:
                    getattr(runner, method)(*args)
                self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")

    def test_nonzero_exit_wins_over_invalid_stdout_and_preserves_stderr(self):
        for method, args, code in (("list", ("Cargo.toml", "base"), 101), ("run", ({"one"},), 100)):
            with self.subTest(method=method):
                diagnostics = StringIO()
                runner = self.child_runner(b"\xc2", b"error: caf\xc3\xa9 \xff\n", code)
                with redirect_stderr(diagnostics), self.assertRaises(Refusal) as problem:
                    getattr(runner, method)(*args)
                self.assertEqual(problem.exception.code, "BOUNDARY-FAILED")
                self.assertIn(f"nextest exited {code}", str(problem.exception))
                self.assertEqual(diagnostics.getvalue(), "error: café \ufffd\n")

    def test_raw_utf8_receipts_and_lossy_diagnostics(self):
        rows = [ReceiptSegments.start, ReceiptSegments.visible,
                dict(ReceiptSegments.passed, stdout="café"), ReceiptSegments.ignored, ReceiptSegments.done]
        run_receipt = "\n".join(json.dumps(row, ensure_ascii=False) for row in rows).encode("utf-8")
        for method, args, output, expected in (
            ("list", ("Cargo.toml", "base"), self.list_receipt.encode("utf-8"), {"one"}),
            ("run", ({"valid"},), run_receipt, {"valid"}),
            ("run", ({"valid"},), run_receipt.replace(b"\n", b"\r\n"), {"valid"}),
        ):
            diagnostics = StringIO()
            with self.subTest(method=method), redirect_stderr(diagnostics):
                runner = self.child_runner(output, b"diagnostic \xff\n")
                self.assertEqual(getattr(runner, method)(*args), expected)
                self.assertEqual(diagnostics.getvalue(), "diagnostic \ufffd\n")
        runner = self.child_runner(run_receipt.replace(b"\n", b"\r"))
        with self.assertRaises(Refusal) as problem:
            runner.run({"valid"})
        self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")

    def test_registered_suite_propagates_nextest_exit_and_utf8_refusals(self):
        suite = {"id": "ordering", "package": "counter", "target": "revisions",
                 "tests": ["valid"], "controls": ["other"]}
        surrogate = json.dumps(ReceiptSegments.start).replace("counter", r"\ud800").encode("utf-8") + b"\n"
        for stdout, code, expected in (
            (b"\xc2", 100, "[BOUNDARY-FAILED]"),
            (b"\xc2", 0, "[BOUNDARY-RECEIPT]"),
            (surrogate, 0, "[BOUNDARY-RECEIPT]"),
        ):
            diagnostics = StringIO()
            with self.subTest(code=code, expected=expected), redirect_stderr(diagnostics):
                runner = self.child_runner(stdout, b"diag \xff\n", code)
                with self.assertRaises(Refusal) as problem:
                    run_cases(runner.checkout, suite)
                self.assertEqual(problem.exception.code, "SUITE-FAILED")
                self.assertIn(expected, str(problem.exception))
                self.assertEqual(diagnostics.getvalue(), "diag \ufffd\n")

    def paired_runner(self, cases, rows):
        binary = ReceiptSegments.start["nextest"]
        run = "\n".join(map(json.dumps, rows)).encode("utf-8")

        def cargo(tool, action, *args, **kwargs):
            output = inventory_receipt(binary, cases) if action == "list" else run
            return SimpleNamespace(returncode=0, stdout=output, stderr=b"")

        checkout = SimpleNamespace(cargo=Mock(side_effect=cargo), environment=dict)
        return ListOrRun(checkout, "counter", "revisions")

    def benchmark_runner(self, passed_name):
        cases = {"valid": {"kind": "test", "ignored": False},
                 "ignored": {"kind": "test", "ignored": True},
                 "speed": {"kind": "bench", "ignored": False}}
        receipt = ReceiptSegments
        name = "counter::revisions$" + passed_name
        rows = [receipt.start, dict(receipt.visible, name=name), dict(receipt.passed, name=name),
                receipt.ignored, receipt.done]
        if passed_name == "ignored":
            rows = [dict(receipt.start, test_count=1), *rows[1:3],
                    dict(receipt.done, ignored=0, filtered_out=2)]
        return self.paired_runner(cases, rows)

    def test_required_benchmark_is_refused_before_running(self):
        runner = self.benchmark_runner("speed")
        with self.assertRaises(Refusal) as problem:
            runner.run({"speed"}, exact=True, features=("extra",))
        self.assertEqual(problem.exception.code, "BOUNDARY-MISSING")
        self.assertEqual(str(problem.exception),
                         "counter::revisions names benchmarks as required tests ['speed']")
        [listing] = runner.checkout.cargo.call_args_list
        self.assertEqual(listing.args[:2], ("nextest", "list"))
        self.assertEqual(listing.args[listing.args.index("--features") + 1], "extra")

    def test_whole_run_excludes_benchmarks_and_checks_passing_names_against_inventory(self):
        runner = self.benchmark_runner("valid")
        self.assertEqual(runner.run(set()), {"valid"})
        run_args = runner.checkout.cargo.call_args.args
        self.assertIn("-E", run_args)
        self.assertEqual(run_args[run_args.index("-E") + 1], "not (test(=speed))")
        for name in ("speed", "ignored", "unlisted"):
            with self.subTest(name=name):
                with self.assertRaises(Refusal) as problem:
                    self.benchmark_runner(name).run(set())
                self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")
                self.assertEqual(str(problem.exception),
                                 f"counter::revisions credited cases outside the test inventory {[name]}")

    def test_filtered_run_counts_for_exact_selection_but_not_for_whole_target(self):
        cases = dict.fromkeys(("valid", "omitted"), {"kind": "test", "ignored": False})
        receipt = ReceiptSegments
        partial = [dict(receipt.start, test_count=1), receipt.visible, receipt.passed,
                   dict(receipt.done, ignored=0, filtered_out=1)]
        self.assertEqual(self.paired_runner(cases, partial).run({"valid"}, exact=True), {"valid"})
        for required in (set(), {"valid"}):
            with self.subTest(required=required):
                with self.assertRaises(Refusal) as problem:
                    self.paired_runner(cases, partial).run(required)
                self.assertEqual(problem.exception.code, "BOUNDARY-MISSING")
                self.assertIn("omitted", str(problem.exception))
        other = "counter::revisions$omitted"
        complete = [receipt.start, receipt.visible, receipt.passed,
                    dict(receipt.visible, name=other), dict(receipt.passed, name=other),
                    dict(receipt.done, passed=2, ignored=0)]
        self.assertEqual(self.paired_runner(cases, complete).run(set()), {"valid", "omitted"})

    def test_ignored_benchmark_does_not_change_whole_target_coverage(self):
        cases = {"valid": {"kind": "test", "ignored": False},
                 "ignored": {"kind": "bench", "ignored": True}}
        receipt = ReceiptSegments
        complete = [receipt.start, receipt.visible, receipt.passed, receipt.ignored, receipt.done]
        excluded = [dict(receipt.start, test_count=1), receipt.visible, receipt.passed,
                    dict(receipt.done, ignored=0, filtered_out=1)]
        for rows in (complete, excluded):
            self.assertEqual(self.paired_runner(cases, rows).run(set()), {"valid"})

    def test_run_must_account_for_the_listed_ignored_cases(self):
        cases = {"valid": {"kind": "test", "ignored": False},
                 "omitted": {"kind": "test", "ignored": False},
                 "ignored": {"kind": "test", "ignored": True}}
        receipt = ReceiptSegments
        first = [receipt.start, receipt.ignored, dict(receipt.done, passed=0, filtered_out=1)]
        last = [receipt.start, receipt.visible, receipt.passed, dict(receipt.done, filtered_out=1)]
        self.assertEqual(self.paired_runner(cases, first + last).run({"valid"}, exact=True), {"valid"})
        for name in ("omitted", "unlisted"):
            fake_skip = dict(receipt.ignored, name="counter::revisions$" + name)
            for terminal in ([], [dict(fake_skip, event="ignored")]):
                rows = last[:-1] + [fake_skip, *terminal, dict(receipt.done, filtered_out=0)]
                with self.subTest(name=name, terminal=terminal):
                    with self.assertRaises(Refusal) as problem:
                        self.paired_runner(cases, rows).run({"valid"}, exact=True)
                    self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")
        missing_skip = [dict(receipt.start, test_count=1), receipt.visible, receipt.passed,
                        dict(receipt.done, ignored=0, filtered_out=2)]
        with self.assertRaises(Refusal) as problem:
            self.paired_runner(cases, missing_skip).run({"valid"}, exact=True)
        self.assertEqual(problem.exception.code, "BOUNDARY-RECEIPT")


class SuiteOwnership(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name).resolve()
        alias = root / "alias"
        alias.symlink_to(root, target_is_directory=True)
        self.checkout = SimpleNamespace(root=root, skill=root / "skill", api=root / "api")
        self.alias = alias
        self.packages = {}
        for name in ("ledger", "worker"):
            manifest = root / "api/crates" / name / "Cargo.toml"
            self.packages[name] = {"manifest_path": str(manifest), "features": [],
                                   "targets": [{"name": "boundary", "kind": ["test"]}]}
        self.probe = {"id": "write", "phase": "agreement", "package": "ledger", "owners": ["ledger"],
                      "target": "boundary", "tests": ["commits"], "controls": ["detect_stale"]}
        self.rule = {"owner": "ledger", "phase": "agreement", "rule": "Record once", "checks": ["write"]}
        self.registry = self.checkout.api / "formal/checks.json"
        self.local = root / "api/crates/ledger/formal/checks.json"
        self.write(self.registry, [], [])
        self.write(self.local, [self.probe], [self.rule])

    def write(self, path, checks, rules):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"schema": 1, "checks": checks, "requirements": rules}))

    def read(self):
        return catalog(self.checkout, self.packages)

    def test_symlinked_root_and_local_registration(self):
        self.checkout = SimpleNamespace(root=self.alias, skill=self.alias / "skill", api=self.alias / "api")
        self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))
        surrogate = json.dumps(
            {"schema": 1, "checks": [], "requirements": [dict(self.rule, rule="X", checks=[])]}
        ).replace('"X"', r'"\ud800"')
        for text in (
            "{}", "{", "[" * 2000 + "]" * 2000, "5" * 5000, surrogate,
            r'{"schema": 1, "checks": [], "requ\u0069rements": [], "requirements": []}',
            '{"schema": 1e400, "checks": [], "requirements": []}',
        ):
            with self.subTest(text=text[:80]):
                self.local.write_text(text, encoding="utf-8")
                with self.assertRaises(Refusal) as refused:
                    self.read()
                self.assertEqual(refused.exception.code, "SUITE-OWNER")

    def test_broken_registration_symlink_is_refused(self):
        outside = self.checkout.root.parent / "missing-outside.json"
        inside = self.checkout.root / "missing-inside.json"
        integ = self.checkout.api / "tests/integration/probe/checks.json"
        integ.parent.mkdir(parents=True)
        self.local.unlink()
        for path, target in ((self.local, inside), (self.local, outside), (integ, inside), (integ, outside)):
            with self.subTest(path=path.name, target=target.name):
                path.symlink_to(target)
                try:
                    with self.assertRaises(Refusal) as refused:
                        self.read()
                    self.assertEqual(refused.exception.code, "SUITE-OWNER")
                finally:
                    path.unlink()

    def test_broken_registration_directory_symlink_is_refused(self):
        integration = self.checkout.api / "tests/integration"
        probe = integration / "probe"
        probe.mkdir(parents=True)
        self.local.unlink()
        self.assertEqual(self.read(), ({}, []))

        missing = self.checkout.root / "missing-directory"
        for directory in (self.local.parent, probe, integration, integration.parent):
            with self.subTest(directory=directory.relative_to(self.checkout.root)):
                directory.rmdir()
                directory.symlink_to(missing, target_is_directory=True)
                try:
                    with self.assertRaisesRegex(Refusal, "Cannot resolve check registration directory") as refused:
                        self.read()
                    self.assertEqual(refused.exception.code, "SUITE-OWNER")
                finally:
                    directory.unlink()

    def test_registration_directory_symlinks_can_resolve_in_checkout(self):
        storage = self.checkout.root / "suite-inputs"
        registration = storage / "checks.json"
        self.write(registration, [self.probe], [self.rule])
        self.local.unlink()
        self.local.parent.rmdir()
        self.local.parent.symlink_to(storage, target_is_directory=True)
        self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))
        self.local.parent.unlink()

        integration = self.checkout.api / "tests/integration"
        integration.mkdir(parents=True)
        (integration / "probe").symlink_to(storage, target_is_directory=True)
        self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))

    def test_regular_files_next_to_integration_directories_are_allowed(self):
        self.local.unlink()
        integration = self.checkout.api / "tests/integration"
        integration.mkdir(parents=True)
        (integration / "README.md").write_text("notes\n", encoding="utf-8")
        (integration / "helper.rs").write_text("// helper\n", encoding="utf-8")
        (integration / ".DS_Store").write_bytes(b"\x00\x01")
        shared_note = self.checkout.root / "README.md"
        shared_note.write_text("root notes\n", encoding="utf-8")
        (integration / "linked-readme.md").symlink_to(shared_note)
        unreadable = integration / "private.txt"
        unreadable.write_text("hidden\n", encoding="utf-8")
        os.chmod(unreadable, 0o000)
        self.addCleanup(os.chmod, unreadable, 0o600)

        self.assertEqual(self.read(), ({}, []))
        self.write(integration / "probe/checks.json", [self.probe], [self.rule])
        self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))

    def test_non_directory_and_special_registration_paths_are_refused(self):
        self.local.unlink()
        note = self.checkout.root / "note.txt"
        note.write_text("not a directory\n", encoding="utf-8")
        integration = self.checkout.api / "tests/integration"
        integration.mkdir(parents=True)

        for directory in (self.local.parent, integration, integration.parent):
            directory.rmdir()
            for kind in ("file", "symlink", "loop"):
                with self.subTest(directory=directory.relative_to(self.checkout.root), kind=kind):
                    if kind == "file":
                        directory.write_text("not a directory\n", encoding="utf-8")
                    elif kind == "symlink":
                        directory.symlink_to(note)
                    else:
                        directory.symlink_to(directory)
                    try:
                        with self.assertRaisesRegex(Refusal, "Cannot resolve check registration directory") as refused:
                            self.read()
                        self.assertEqual(refused.exception.code, "SUITE-OWNER")
                    finally:
                        directory.unlink()

        integration.mkdir(parents=True)
        trailing = integration / "note-slash"
        trailing.symlink_to(str(note) + "/")
        try:
            with self.assertRaisesRegex(Refusal, "Cannot resolve check registration directory") as refused:
                self.read()
            self.assertEqual(refused.exception.code, "SUITE-OWNER")
        finally:
            trailing.unlink()

        self.local.parent.mkdir(parents=True)
        self.local.symlink_to(self.local)
        try:
            with self.assertRaises(Refusal) as refused:
                self.read()
            self.assertEqual(refused.exception.code, "SUITE-OWNER")
        finally:
            self.local.unlink()

        if hasattr(os, "mkfifo"):
            os.mkfifo(self.local)
            try:
                with self.assertRaises(Refusal) as refused:
                    self.read()
                self.assertEqual(refused.exception.code, "SUITE-OWNER")
            finally:
                self.local.unlink()
            pipe = integration / "pipe"
            os.mkfifo(pipe)
            try:
                with self.assertRaisesRegex(Refusal, "Cannot resolve check registration directory") as refused:
                    self.read()
                self.assertEqual(refused.exception.code, "SUITE-OWNER")
            finally:
                pipe.unlink()

    def test_unreadable_or_unsearchable_registration_directories_are_refused(self):
        if hasattr(os, "geteuid") and os.geteuid() == 0:
            self.skipTest("permission checks do not apply as root")
        integration = self.checkout.api / "tests/integration"
        probe = integration / "probe"
        self.write(probe / "checks.json", [self.probe], [self.rule])
        self.local.unlink()

        for path, mode in (
            (integration, 0o111),
            (integration, 0o000),
            (probe, 0o000),
            (integration.parent, 0o000),
        ):
            with self.subTest(path=path.relative_to(self.checkout.root), mode=oct(mode)):
                os.chmod(path, mode)
                try:
                    with self.assertRaises(Refusal) as refused:
                        self.read()
                    self.assertEqual(refused.exception.code, "SUITE-OWNER")
                finally:
                    os.chmod(path, 0o700)

        (probe / "checks.json").unlink()
        self.write(self.local, [self.probe], [self.rule])
        for mode in (0o000, 0o600):
            with self.subTest(path="formal", mode=oct(mode)):
                os.chmod(self.local.parent, mode)
                try:
                    with self.assertRaises(Refusal) as refused:
                        self.read()
                    self.assertEqual(refused.exception.code, "SUITE-OWNER")
                finally:
                    os.chmod(self.local.parent, 0o700)

    def test_outside_checkout_directory_and_bounce_back_symlinks_are_refused(self):
        outside_dir = TemporaryDirectory()
        self.addCleanup(outside_dir.cleanup)
        outside = Path(outside_dir.name).resolve()

        storage = self.checkout.root / "nested/suite-inputs"
        self.write(storage / "checks.json", [self.probe], [self.rule])
        self.local.unlink()
        self.local.parent.rmdir()

        # Relative in-checkout symlinks and symlinked checkout roots continue to resolve.
        self.local.parent.symlink_to("../../../nested/suite-inputs", target_is_directory=True)
        self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))
        self.local.parent.unlink()

        tests_storage = self.checkout.root / "nested/tests-root"
        tests_storage.mkdir(parents=True)
        (self.checkout.api / "tests").symlink_to(tests_storage, target_is_directory=True)
        self.assertEqual(self.read(), ({}, []))
        (tests_storage / "integration").mkdir()
        (tests_storage / "integration/probe").symlink_to("../../suite-inputs", target_is_directory=True)
        link_root = outside / "repo-link"
        link_root.symlink_to(self.checkout.root, target_is_directory=True)
        linked = SimpleNamespace(root=link_root, skill=link_root / "skill", api=link_root / "api")
        self.assertEqual(catalog(linked, self.packages), ({"write": self.probe}, [self.rule]))
        (self.checkout.api / "tests").unlink()

        def assert_outside():
            with self.assertRaisesRegex(Refusal, "Registration outside the checkout") as refused:
                self.read()
            self.assertEqual(refused.exception.code, "SUITE-OWNER")

        # Empty outside directories and relative .. escapes are refused.
        rel_outside = os.path.relpath(outside, self.local.parent.parent)
        for target in (outside, rel_outside):
            with self.subTest(case="formal-outside", target=str(target)):
                self.local.parent.symlink_to(target, target_is_directory=True)
                try:
                    assert_outside()
                finally:
                    self.local.parent.unlink()

        (self.checkout.api / "tests").symlink_to(outside, target_is_directory=True)
        try:
            assert_outside()
        finally:
            (self.checkout.api / "tests").unlink()

        integration = self.checkout.api / "tests/integration"
        integration.parent.mkdir(parents=True)
        integration.symlink_to(outside, target_is_directory=True)
        try:
            assert_outside()
        finally:
            integration.unlink()

        integration.mkdir()
        ext_note = outside / "notes.txt"
        ext_note.write_text("external\n", encoding="utf-8")
        for name, target in (("probe", outside), ("notes.txt", ext_note)):
            with self.subTest(case="integration-outside", name=name):
                entry = integration / name
                entry.symlink_to(target)
                try:
                    assert_outside()
                finally:
                    entry.unlink()

        # Symlinks that bounce outside the checkout and back into it are refused.
        (outside / "checks.json").symlink_to(storage / "checks.json")
        (outside / "probe").symlink_to(storage, target_is_directory=True)
        (outside / "integration").mkdir()
        (outside / "integration/probe").symlink_to(storage, target_is_directory=True)

        self.local.parent.symlink_to(outside, target_is_directory=True)
        try:
            assert_outside()
        finally:
            self.local.parent.unlink()

        self.local.parent.mkdir()
        self.local.symlink_to(outside / "checks.json")
        try:
            assert_outside()
        finally:
            self.local.unlink()

        (integration / "probe").symlink_to(outside, target_is_directory=True)
        try:
            assert_outside()
        finally:
            (integration / "probe").unlink()

        integration.rmdir()
        integration.symlink_to(outside, target_is_directory=True)
        try:
            assert_outside()
        finally:
            integration.unlink()

        integration.parent.rmdir()
        integration.parent.symlink_to(outside, target_is_directory=True)
        try:
            assert_outside()
        finally:
            integration.parent.unlink()

        real_shared = self.checkout.root / "real-shared.json"
        self.write(real_shared, [], [])
        (outside / "shared.json").symlink_to(real_shared)
        self.registry.unlink()
        self.registry.symlink_to(outside / "shared.json")
        try:
            assert_outside()
        finally:
            self.registry.unlink()

        self.registry.parent.rmdir()
        self.registry.parent.symlink_to(outside, target_is_directory=True)
        try:
            assert_outside()
        finally:
            self.registry.parent.unlink()

    def test_unsearchable_directory_cannot_be_traversed_via_parent_reference(self):
        if hasattr(os, "geteuid") and os.geteuid() == 0:
            self.skipTest("permission checks do not apply as root")
        locked = self.checkout.root / "locked"
        locked.mkdir()
        storage = self.checkout.root / "suite-inputs"
        self.write(storage / "checks.json", [self.probe], [self.rule])
        note = self.checkout.root / "README.md"
        note.write_text("notes\n", encoding="utf-8")
        integration = self.checkout.api / "tests/integration"
        integration.mkdir(parents=True)
        self.local.unlink()
        self.local.parent.rmdir()

        for case, link, target in (
            ("formal-through-locked", self.local.parent, "../../../locked/../suite-inputs"),
            ("formal-ending-dotdot", self.local.parent, "../../../locked/.."),
            ("sibling-through-locked", integration / "note-link", "../../../locked/../README.md"),
        ):
            for mode in (0o000, 0o600):
                with self.subTest(case=case, mode=oct(mode)):
                    link.symlink_to(target)
                    os.chmod(locked, mode)
                    try:
                        with self.assertRaisesRegex(Refusal, "Cannot resolve check registration directory") as refused:
                            self.read()
                        self.assertEqual(refused.exception.code, "SUITE-OWNER")
                    finally:
                        os.chmod(locked, 0o700)
                        link.unlink()

    def test_symlinked_checkout_keeps_real_root_boundary_and_supports_spaces_and_aliases(self):
        outer = TemporaryDirectory()
        self.addCleanup(outer.cleanup)
        base = Path(outer.name).resolve()
        real = base / "real area/my repo"
        (base / "sub").mkdir()
        real.mkdir(parents=True)

        work_link = base / "work link"
        work_link.symlink_to(real.parent, target_is_directory=True)
        repo_link = base / "my repo link"
        repo_link.symlink_to(work_link / "my repo", target_is_directory=True)

        integ_probe = dict(self.probe, id="integ_check", phase="locks", package="worker", owners=["worker"])
        self.write(real / "api/formal/checks.json", [], [])
        self.write(real / "nested dir/suite inputs/checks.json", [self.probe], [self.rule])
        ledger_dir = real / "api/crates/ledger crate"
        ledger_dir.mkdir(parents=True)
        (ledger_dir / "formal").symlink_to("../../../nested dir/suite inputs", target_is_directory=True)
        (real / "api/crates/worker crate/formal").mkdir(parents=True)
        integration = real / "api/tests/integration"
        self.write(integration / "probe suite/checks.json", [integ_probe], [])
        (integration / "optional empty").mkdir()
        (integration / "read me.txt").write_text("notes\n", encoding="utf-8")
        (real / "root note.txt").write_text("root\n", encoding="utf-8")
        (integration / "linked note.txt").symlink_to("../../../root note.txt")

        expected = ({"write": self.probe, "integ_check": integ_probe}, [self.rule])
        for checkout_root, ledger_root in (
            (repo_link, work_link / "my repo"),
            (base / "sub/../my repo link", repo_link),
        ):
            with self.subTest(checkout_root=str(checkout_root), ledger_root=str(ledger_root)):
                linked = SimpleNamespace(root=checkout_root, skill=checkout_root / "my skill", api=checkout_root / "api")
                packages = {
                    "ledger": {"manifest_path": str(ledger_root / "api/crates/ledger crate/Cargo.toml"),
                               "features": [], "targets": [{"name": "boundary", "kind": ["test"]}]},
                    "worker": {"manifest_path": str(real / "api/crates/worker crate/Cargo.toml"),
                               "features": [], "targets": [{"name": "boundary", "kind": ["test"]}]},
                }
                self.assertEqual(catalog(linked, packages), expected)

        # In-tree symlinks must not bounce through the external checkout symlink.
        (ledger_dir / "formal").unlink()
        (ledger_dir / "formal").symlink_to(repo_link / "nested dir/suite inputs", target_is_directory=True)
        linked = SimpleNamespace(root=repo_link, skill=repo_link / "my skill", api=repo_link / "api")
        packages = {
            "ledger": {"manifest_path": str(repo_link / "api/crates/ledger crate/Cargo.toml"),
                       "features": [], "targets": [{"name": "boundary", "kind": ["test"]}]},
            "worker": {"manifest_path": str(repo_link / "api/crates/worker crate/Cargo.toml"),
                       "features": [], "targets": [{"name": "boundary", "kind": ["test"]}]},
        }
        with self.assertRaisesRegex(Refusal, "Registration outside the checkout") as refused:
            catalog(linked, packages)
        self.assertEqual(refused.exception.code, "SUITE-OWNER")

        # Restore in-tree link and confirm lost required shared registration still fails.
        (ledger_dir / "formal").unlink()
        (ledger_dir / "formal").symlink_to("../../../nested dir/suite inputs", target_is_directory=True)
        (real / "api/formal/checks.json").unlink()
        with self.assertRaisesRegex(Refusal, "Invalid check registration") as refused:
            catalog(linked, packages)
        self.assertEqual(refused.exception.code, "SUITE-OWNER")

    def test_unsearchable_directory_cannot_be_traversed_via_dot_reference(self):
        if hasattr(os, "geteuid") and os.geteuid() == 0:
            self.skipTest("permission checks do not apply as root")
        locked = self.checkout.root / "locked"
        locked.mkdir()
        storage = self.checkout.root / "suite-inputs"
        self.write(storage / "checks.json", [self.probe], [self.rule])
        note = self.checkout.root / "note.txt"
        note.write_text("notes\n", encoding="utf-8")
        integration = self.checkout.api / "tests/integration"
        integration.parent.mkdir(parents=True)
        self.local.unlink()
        self.local.parent.rmdir()

        # Searchable directory targets ending in /. or /./ continue to resolve.
        for suffix in ("/.", "/./"):
            with self.subTest(searchable_suffix=suffix):
                self.local.parent.symlink_to("../../../suite-inputs" + suffix, target_is_directory=True)
                try:
                    self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))
                finally:
                    self.local.parent.unlink()

        # Unsearchable directories cannot be traversed via /. or /./ even when empty.
        for case, link, target in (
            ("integration-dot", integration, "../../locked/."),
            ("integration-dot-slash", integration, "../../locked/./"),
            ("formal-dot", self.local.parent, "../../../locked/."),
            ("formal-dot-slash", self.local.parent, "../../../locked/./"),
        ):
            for mode in (0o000, 0o600):
                with self.subTest(case=case, mode=oct(mode)):
                    link.symlink_to(target, target_is_directory=True)
                    os.chmod(locked, mode)
                    try:
                        with self.assertRaisesRegex(Refusal, "Cannot resolve check registration directory") as refused:
                            self.read()
                        self.assertEqual(refused.exception.code, "SUITE-OWNER")
                    finally:
                        os.chmod(locked, 0o700)
                        link.unlink()

        # Regular-file targets ending in /./ remain refused next to integration dirs.
        integration.mkdir()
        link = integration / "note-dot-slash"
        link.symlink_to("../../../note.txt/./")
        try:
            with self.assertRaisesRegex(Refusal, "Cannot resolve check registration directory") as refused:
                self.read()
            self.assertEqual(refused.exception.code, "SUITE-OWNER")
        finally:
            link.unlink()

    def test_local_file_cannot_supply_another_packages_registration(self):
        for checks, rules in (([dict(self.probe, package="worker", owners=["worker"])], []),
                              ([], [dict(self.rule, owner="worker", checks=[])])):
            with self.subTest(checks=checks, rules=rules):
                self.write(self.local, checks, rules)
                with self.assertRaises(Refusal) as refused:
                    self.read()
                self.assertEqual(refused.exception.code, "SUITE-OWNER")

    def test_validate_references_after_loading_all_packages(self):
        self.write(self.local, [self.probe], [])
        self.write(self.registry, [], [self.rule])
        self.assertEqual(self.read(), ({"write": self.probe}, [self.rule]))
        for change in ({"checks": ["absent"]}, {"phase": "locks"}, {"owner": "worker"}):
            with self.subTest(change=change):
                self.write(self.registry, [], [dict(self.rule, **change)])
                with self.assertRaises(Refusal):
                    self.read()
        self.write(self.registry, [], [dict(self.rule, checks=[])])
        self.assertEqual(self.read()[1][0]["checks"], [])

    def test_only_exploration_can_name_store_prerequisites(self):
        for phase in ("agreement", "locks"):
            for change in ({"agreement": ["write"]}, {"storage": True}):
                with self.subTest(phase=phase, change=change):
                    extra = dict(self.probe, id="extra", phase=phase, **change)
                    self.write(self.registry, [extra], [])
                    with self.assertRaises(Refusal):
                        self.read()

    def test_changes_to_either_the_host_or_an_owner_select_the_suite(self):
        probe = dict(self.probe, owners=["worker"])
        self.write(self.local, [probe], [])
        for changed in ("ledger", "worker"):
            with self.subTest(changed=changed):
                selection = SimpleNamespace(crates=[changed], affected=[changed])
                suites, pending = selected(self.checkout, self.packages, selection, "agreement")
                self.assertEqual(suites, [probe])
                self.assertEqual(pending, [])

    def search(self, **fields):
        suite = dict(self.probe, id="search", phase="exploration", package="worker", owners=["worker"],
                     storage=True, agreement=["write"])
        suite.update(fields)
        return suite

    def test_agreement_change_reselects_the_dependent_search(self):
        search = self.search()
        self.write(self.registry, [search, self.search(id="local", storage=False, agreement=[])], [])
        for host in ("worker", "ledger"):
            selection = SimpleNamespace(crates=[host], affected=[])
            suites, pending = selected(self.checkout, self.packages, selection, "exploration")
            self.assertEqual([row["id"] for row in suites],
                             ["write", "search"] if host == "ledger" else ["write", "local", "search"])
            self.assertEqual(pending, [])

    def test_open_store_rule_stops_a_cross_package_search_before_execution(self):
        from registered_checks import run

        self.write(self.registry, [self.search()], [])
        self.write(self.local, [self.probe], [self.rule, dict(self.rule, checks=[], rule="Compare writes")])
        selection = SimpleNamespace(crates=["worker"], affected=[])
        for phase in ("agreement", "exploration"):
            with self.subTest(phase=phase):
                with self.assertRaisesRegex(Refusal, "ledger: Compare writes") as refused:
                    run(self.checkout, self.packages, selection, phase, {})
                self.assertEqual(refused.exception.code, "SUITE-MISSING")

    def test_search_runs_all_required_store_checks_once(self):
        self.write(self.registry, [self.search()], [])
        extra = dict(self.probe, id="read", tests=["read_back"])
        self.write(self.local, [self.probe, extra], [dict(self.rule, checks=["write", "read"])])
        selection = SimpleNamespace(crates=[], affected=["worker"])
        for phase in ("agreement", "exploration"):
            suites, pending = selected(self.checkout, self.packages, selection, phase)
            expected = ["read", "write"] + (["search"] if phase == "exploration" else [])
            self.assertEqual([row["id"] for row in suites], expected)
            self.assertEqual(pending, [])

    def test_indirect_agreement_host_reselects_the_search(self):
        for name in ("other", "host", "audit"):
            self.packages[name] = dict(self.packages["worker"], manifest_path=self.checkout.api / name / "Cargo.toml")
        joint = dict(self.probe, id="read", package="host", owners=["ledger", "other"])
        audit = dict(self.probe, id="audit", package="audit", owners=["other"])
        self.write(self.registry, [self.search(), joint, audit], [
            dict(self.rule, checks=["write", "read"]),
            dict(self.rule, owner="other", checks=["read", "audit"]),
        ])
        for host in ("host", "audit"):
            selection = SimpleNamespace(crates=[host], affected=[])
            for phase in ("agreement", "exploration"):
                with self.subTest(host=host, phase=phase):
                    suites, pending = selected(self.checkout, self.packages, selection, phase)
                    expected = ["audit", "read", "write"] + (["search"] if phase == "exploration" else [])
                    self.assertEqual([row["id"] for row in suites], expected)
                    self.assertEqual(pending, [])

    def test_store_change_reports_the_search_owners_open_rule(self):
        from registered_checks import run
        from unittest.mock import patch

        rule = dict(self.rule, phase="exploration", owner="worker", checks=[], rule="Check restarts")
        self.write(self.registry, [self.search()], [rule])
        selection = SimpleNamespace(crates=["ledger"], affected=[])
        with patch("registered_checks.run_cases") as execute:
            with self.assertRaisesRegex(Refusal, "worker: Check restarts") as refused:
                run(self.checkout, self.packages, selection, "exploration", {})
            execute.assert_not_called()
        self.assertEqual(refused.exception.code, "SUITE-MISSING")

    def test_unchanged_store_prerequisite_does_not_select_an_unrelated_search(self):
        self.packages["other"] = dict(self.packages["worker"], manifest_path=self.checkout.api / "other/Cargo.toml")
        audit = dict(self.probe, id="audit", package="other", owners=["other"])
        first = self.search(agreement=["write", "audit"])
        second = self.search(id="unrelated", agreement=["audit"])
        self.write(self.registry, [first, second, audit], [dict(self.rule, owner="other", checks=["audit"])])
        selection = SimpleNamespace(crates=["ledger"], affected=[])
        suites, pending = selected(self.checkout, self.packages, selection, "exploration")
        self.assertEqual([row["id"] for row in suites], ["audit", "write", "search"])
        self.assertEqual(pending, [])


class SuiteObligations(unittest.TestCase):
    shared = "api/formal/checks.json"
    legacy = ".agents/skills/cma-crate-change/data/checks.json"
    local = "api/components/journal/formal/checks.json"
    integration = "api/tests/integration/witness/checks.json"

    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name).resolve()
        self.checkout = Checkout(root / ".agents/skills/verify")
        self.checkout.git("init", "-q")
        self.write(root, self.shared)
        self.case = {"id": "observe", "phase": "locks", "package": "journal", "owners": ["journal"],
                     "target": "records", "tests": ["read", "commit"], "controls": ["lose_read", "lose_commit"],
                     "features": ["virtual-clock"]}
        self.rule = {"phase": "locks", "owner": "journal", "rule": "Observe each committed record.",
                     "checks": ["observe"]}

    def packages(self, root):
        return {name: {"manifest_path": root / "api/components" / name / "Cargo.toml",
                       "targets": [{"kind": ["test"], "name": "records"}], "features": {"virtual-clock": []}}
                for name in ("journal", "reader")}

    def write(self, root, path, checks=(), requirements=()):
        file = root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(json.dumps({"schema": 1, "checks": list(checks), "requirements": list(requirements)}),
                        encoding="utf-8")

    def tree(self, path, checks=(), rules=()):
        self.write(self.checkout.root, path, checks, rules)
        self.checkout.git("add", "--", path)
        base = self.checkout.git("write-tree").stdout.strip()
        (self.checkout.root / path).unlink()
        self.checkout.git("rm", "--cached", "--", path)
        self.write(self.checkout.root, self.shared)
        return base

    def plan(self, base, owner="journal", *, full=False, removed=None):
        selection = Selection(base, "head", [], [owner], [], [], full, "fixture")
        current = self.packages(self.checkout.root)
        if removed:
            del current[removed]
        with patch("scope.previous_packages", side_effect=lambda _, root: self.packages(root)):
            return registered_checks.plan(self.checkout, current, selection, "comparison")

    def test_case_and_requirement_deletion_keeps_each_phase_required(self):
        for phase, path in (("agreement", self.shared), ("exploration", self.local),
                            ("locks", self.integration)):
            with self.subTest(phase=phase):
                base = self.tree(path, [dict(self.case, phase=phase)], [dict(self.rule, phase=phase)])
                planned = self.plan(base)
                suites, pending = planned[phase]
                self.assertEqual(suites, [])
                self.assertTrue(any(f"{phase} check observe" in detail for detail in pending))
                self.assertTrue(any(self.rule["rule"] in detail for detail in pending))
                with patch("registered_checks.run_cases") as execute:
                    with self.assertRaises(Refusal) as refused:
                        registered_checks.run(self.checkout, {}, None, phase, {}, planned=planned)
                    self.assertEqual(refused.exception.code, "SUITE-MISSING")
                    execute.assert_not_called()

    def test_open_requirement_can_move_and_be_filled(self):
        opened = dict(self.rule, checks=[])
        base = self.tree(self.legacy, rules=[opened])
        self.assertIn(opened["rule"], self.plan(base)["locks"][1][0])
        self.write(self.checkout.root, self.integration, requirements=[opened])
        self.assertEqual(self.plan(base)["locks"], ([], [f"journal: {opened['rule']}"]))
        self.write(self.checkout.root, self.integration, requirements=[self.rule])
        self.write(self.checkout.root, self.local, checks=[self.case])
        self.assertEqual(self.plan(base)["locks"], ([self.case], []))

    def test_moved_check_retains_its_owners_and_named_cases(self):
        original = dict(self.case, owners=["journal", "reader"])
        base = self.tree(self.legacy, [original], [self.rule])
        moved = dict(original, owners=["reader", "journal"], tests=["commit", "read"],
                     controls=["lose_commit", "lose_read", "lose_order"])
        self.write(self.checkout.root, self.integration, [moved], [self.rule])
        self.assertEqual(self.plan(base, "reader")["locks"], ([moved], []))
        for field, retained, dropped in (("owners", ["journal"], "reader"),
                                          ("tests", ["read"], "commit"),
                                          ("controls", ["lose_read"], "lose_commit"),
                                          ("features", [], "virtual-clock")):
            with self.subTest(field=field):
                self.write(self.checkout.root, self.integration, [dict(moved, **{field: retained})], [self.rule])
                self.assertTrue(any(f"removed {field} ['{dropped}']" in item
                                    for item in self.plan(base, "reader")["locks"][1]))

    def test_requirement_cannot_drop_a_case_still_registered(self):
        second = dict(self.case, id="confirm")
        base = self.tree(self.shared, [self.case, second], [dict(self.rule, checks=["observe", "confirm"])])
        self.write(self.checkout.root, self.shared, [self.case, second], [self.rule])
        suites, pending = self.plan(base)["locks"]
        self.assertEqual(suites, [second, self.case])
        self.assertTrue(any("removed checks ['confirm']" in item for item in pending))

    def test_search_requires_its_prior_store_agreement(self):
        agree = dict(self.case, id="store-read", phase="agreement")
        search = dict(self.case, id="search", phase="exploration", package="reader", owners=["reader"],
                      storage=True, agreement=["store-read"])
        open_rule = dict(self.rule, phase="agreement", checks=[])
        base = self.tree(self.shared, [agree, search], [open_rule])
        self.write(self.checkout.root, self.shared, [agree, search])
        self.assertIn(open_rule["rule"], self.plan(base, "reader")["agreement"][1][0])
        self.write(self.checkout.root, self.shared, [agree, dict(search, storage=False, agreement=[])], [open_rule])
        planned = self.plan(base, "reader")
        self.assertTrue(any("store-read" in item for item in planned["agreement"][1]))
        self.assertTrue(any("removed agreement" in item for item in planned["exploration"][1]))
        with patch("registered_checks.run_cases") as execute:
            with self.assertRaisesRegex(Refusal, "Missing agreement cases") as refused:
                registered_checks.run(self.checkout, {}, None, "exploration", {}, planned=planned)
            self.assertEqual(refused.exception.code, "SUITE-MISSING")
            execute.assert_not_called()

    def test_unrelated_or_absent_obligations_remain_not_applicable(self):
        base = self.tree(self.shared, [self.case], [self.rule])
        self.assertEqual(self.plan(base, "reader")["locks"], ([], []))
        self.assertEqual(self.plan(None)["locks"], ([], []))

    def test_full_comparison_retains_the_obligations_of_a_removed_package(self):
        base = self.tree(self.local, [self.case], [self.rule])
        suites, pending = self.plan(base, "reader", full=True, removed="journal")["locks"]
        self.assertEqual(suites, [])
        self.assertTrue(any(self.rule["rule"] in item for item in pending))
